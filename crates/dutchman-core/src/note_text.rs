//! The converter's notes in the languages the front ends offer.
//!
//! A note is written in English, with its names and numbers inside the sentence, and reports
//! keep it that way. A front end showing another language looks the sentence up here: each
//! entry of `notes/en.json` is one English template with `{name}` placeholders, and
//! `notes/<tag>.json` holds its translation. A note is translated only when a whole template
//! matches it and every placeholder's value is of that placeholder's kind, so a reworded note,
//! a new one, or a doubtful match stays in English.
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

    /// The language of a tag such as `fr`, `es-MX`, `de_AT`, or `pt_PT.UTF-8`; the region does
    /// not matter, so European Portuguese gets the Brazilian catalog. Chinese is the exception:
    /// the catalog is Simplified, so a tag for Traditional Chinese selects nothing. English
    /// and languages without a catalog give `None`.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let tag = tag.split(['.', '@']).next()?;
        let mut subtags = tag.split(['-', '_']);
        let language = subtags.next()?.to_ascii_lowercase();
        match language.as_str() {
            "de" => Some(Self::De),
            "fr" => Some(Self::Fr),
            "es" => Some(Self::Es),
            "pt" => Some(Self::PtBr),
            "zh" if !is_traditional(&subtags.collect::<Vec<_>>()) => Some(Self::ZhCn),
            _ => None,
        }
    }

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

/// Whether the subtags after `zh` mean Traditional Chinese: the script `Hant`, or, with no
/// script, a region that writes it.
fn is_traditional(subtags: &[&str]) -> bool {
    let has = |name: &str| subtags.iter().any(|tag| tag.eq_ignore_ascii_case(name));
    has("Hant") || (!has("Hans") && (has("TW") || has("HK") || has("MO")))
}

struct Entry {
    /// The loss code the note carries, when it has one.
    code: Option<String>,
    /// One clause of a sentence whose clauses are joined with "; ".
    clause: bool,
    /// A fragment that only stands as the value of another entry's placeholder.
    nested: bool,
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
                nested: item.get("nested").and_then(Value::as_bool) == Some(true),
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
    // The longest tail first: a name may hold ": " itself, so never split inside quotes.
    for (at, _) in subject.match_indices(": ") {
        let (Some(part), Some(last)) = (subject.get(..at), subject.get(at + 2..)) else {
            continue;
        };
        if !quotes_pair(part) {
            continue;
        }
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
                && (depth > 0 || !entry.nested)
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
        NoteLanguage::Fr => ("\u{a0}; ", "."),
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

/// Whether `value` is the kind of thing the placeholder `name` stands for. A template is
/// only an instance when every value is, so a name the template does not expect cannot take
/// the next sentence with it.
fn fits(name: &str, value: &str) -> bool {
    if value.is_empty() || value.contains('\n') {
        return false;
    }
    // One sentence or one name: no sentence break and no second clause.
    let single = !value.contains(". ") && !value.contains("; ");
    match name {
        "count" | "missing" | "total" | "rebuilt" | "placed" | "empty" => digits(value),
        "version" => value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.'),
        // A region, shell, or face number or id.
        "region" | "shell" | "face" => !value.contains(char::is_whitespace),
        // A feature kind, never a pronoun.
        "kind" => {
            !matches!(value, "it" | "this" | "that")
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || c == '_' || c == '-')
        }
        // A direction, as `[0.0, 0.0, 1.0]`.
        "front" | "up" => value
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .is_some_and(|inside| inside.chars().all(|c| "0123456789.-+, e".contains(c))),
        // Joint kinds, as `5 revolute, 1 rigid`.
        "kinds" => value.split(", ").all(|item| {
            item.split_once(' ').is_some_and(|(count, kind)| {
                digits(count)
                    && !kind.is_empty()
                    && kind
                        .chars()
                        .all(|c| c.is_ascii_alphabetic() || " _-".contains(c))
            })
        }),
        // A name the template puts quotes around.
        "name" => !value.contains('"'),
        // One part's name with its quotes.
        "part" => value
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
            .is_some_and(|inside| !inside.is_empty() && !inside.contains('"')),
        "what" => single,
        "file" => single && !value.contains(": "),
        "path" => ![
            " its Inventor project file names",
            " folder given",
            " folders given",
            "(the search stopped",
        ]
        .iter()
        .any(|suffix| value.contains(suffix)),
        "names" => single,
        "components" => component_count(value),
        "reason" | "why" => quotes_pair(value),
        _ => false,
    }
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn quotes_pair(value: &str) -> bool {
    value.matches('"').count().is_multiple_of(2)
}

/// The start of an assembly line: `6 components` or `18 of 20 components placed`, with
/// `; 2 placed empty` when some were.
fn component_count(value: &str) -> bool {
    let (head, empty) = match value.split_once("; ") {
        Some((head, tail)) => (head, tail.strip_suffix(" placed empty")),
        None => (value, Some("0")),
    };
    let counted = head == "1 component"
        || head.strip_suffix(" components").is_some_and(digits)
        || head
            .strip_suffix(" components placed")
            .and_then(|counts| counts.split_once(" of "))
            .is_some_and(|(placed, total)| digits(placed) && digits(total));
    counted && empty.is_some_and(digits)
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
        // Reasons, lists, and counts of components are texts with entries of their own.
        let translated = match name {
            "reason" | "why" | "names" | "components" => {
                translate(language, None, value, depth + 1)
            }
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
            "2 von 8 Flächen fehlen im Teil; 1 Kante ist unvollständig: Wir können ihre Kurve \
             noch nicht lesen; SolidCraft hat das Ergebnis nicht geprüft."
        );
        // One clause without an entry leaves the whole sentence in English.
        let unknown = "a body is missing from \"A\"; something new.";
        assert_eq!(note_message(NoteLanguage::De, None, unknown), None);
    }

    #[test]
    fn a_count_never_moves_to_another_part() {
        let joined = "2 of 8 faces are missing from \"Lid\". 1 of 4 faces is missing from \
                      \"Base\".";
        for language in NoteLanguage::ALL {
            assert_eq!(note_message(language, None, joined), None, "{language:?}");
        }
        for one in joined.split_inclusive("\". ") {
            assert!(note_message(NoteLanguage::Fr, None, one.trim_end()).is_some());
        }
    }

    #[test]
    fn a_doubtful_value_keeps_the_whole_sentence_in_english() {
        for doubtful in [
            // A fragment on its own.
            "three holes, and 2 more",
            "1 component",
            // Not a count of components.
            "The lid was checked, no joints",
            // A suffix of the search, not part of the folder's name.
            "not found at its stored path or in the project folder /a, the folder its Inventor \
             project file names",
            // A quoted name holding the separator.
            "feature \"a\": b\": loft is not mapped yet",
            "it is not mapped yet",
        ] {
            assert_eq!(
                note_message(NoteLanguage::De, None, doubtful),
                None,
                "{doubtful}"
            );
        }
        assert!(note_message(NoteLanguage::De, None, "3 components, no joints").is_some());
        assert_eq!(
            note_subject(NoteLanguage::De, "pin.ipt: feature \"a: b\""),
            "pin.ipt: Feature „a: b“"
        );
    }

    /// A value of the kind each placeholder takes.
    fn example(name: &str) -> &'static str {
        match name {
            "count" | "missing" | "total" | "rebuilt" | "placed" | "empty" => "1",
            "version" => "0.69.1",
            "region" | "shell" | "face" => "7",
            "kind" => "loft",
            "front" | "up" => "[0.0, 0.0, 1.0]",
            "kinds" => "1 rigid",
            "part" => "\"Lid\"",
            "components" => "1 component",
            _ => "Pin",
        }
    }

    fn filled(template: &str) -> String {
        names(template)
            .iter()
            .fold(template.to_owned(), |text, name| {
                text.replace(&format!("{{{name}}}"), example(name))
            })
    }

    #[test]
    fn a_report_keeps_every_note_about_one_thing_as_its_entry_has_it() {
        let english: Value = serde_json::from_str(ENGLISH).unwrap();
        let mut notes: Vec<(String, String)> = english
            .as_object()
            .unwrap()
            .iter()
            .filter(|(id, _)| id.split(['.', '_']).any(|part| part == "one"))
            .map(|(id, item)| {
                let text = filled(item["text"].as_str().unwrap());
                (id.clone(), text)
            })
            .collect();
        // The producers that write "(s)" for any count.
        for (id, raw) in [
            (
                "appearance.base_color_one",
                "1 appearance asset(s) were reduced to STYLED_ITEM base colors; unsupported \
                 schemas, textures, and shader properties were not written to STEP",
            ),
            (
                "carrier.not_written_one",
                "1 geometry carrier(s) were not written: Pin",
            ),
            (
                "carrier.construction_one",
                "1 construction-only geometry carrier(s) were not written; the written geometry \
                 does not depend on them: Pin",
            ),
        ] {
            notes.push((id.to_owned(), raw.to_owned()));
        }
        for (id, note) in notes {
            let mut report = crate::Report::default();
            report.push(crate::Severity::Dropped, "part", note);
            let detail = report.losses().first().unwrap().detail.clone();
            let expected = filled(english[&id]["text"].as_str().unwrap());
            assert_eq!(detail, expected, "{id}");
        }
    }

    #[test]
    fn every_placeholder_has_a_kind() {
        let english: Value = serde_json::from_str(ENGLISH).unwrap();
        for item in english.as_object().unwrap().values() {
            for name in names(item["text"].as_str().unwrap()) {
                assert!(fits(name, example(name)), "{name}");
            }
        }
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
