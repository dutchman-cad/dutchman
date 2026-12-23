//! What the converter wrote, in the page's language. The report words everything in English and
//! keeps it that way; each function here matches that English against the catalog templates it
//! was built from, and leaves what it does not recognize as it is. Names, paths, and codes are
//! never translated.

use dutchman::{json, present};
use dutchman_core::{note_message, note_subject};
use serde_json::Value;

use super::{catalogs, fill, is_wide, Lang, Words};
use crate::report::Card;

/// What a template's `{name}` placeholders stood for.
type Values<'a> = Vec<(&'a str, &'a str)>;

/// Matches the start of `source` against `template`, returning the placeholders' values and what
/// follows the match. A placeholder used twice must have the same value both times, and one
/// that counts something must be a number.
fn take<'a>(template: &'a str, source: &'a str) -> Option<(Values<'a>, &'a str)> {
    let mut values: Values<'a> = Vec::new();
    let mut rest = source;
    let mut pattern = template;
    loop {
        let Some((literal, tail)) = pattern.split_once('{') else {
            return Some((values, rest.strip_prefix(pattern)?));
        };
        rest = rest.strip_prefix(literal)?;
        let (key, tail) = tail.split_once('}')?;
        let delimiter = tail.split('{').next().unwrap_or(tail);
        let end = if delimiter.is_empty() {
            tail.is_empty().then_some(rest.len())?
        } else {
            rest.find(delimiter)?
        };
        let value = rest.get(..end)?;
        let counts = matches!(
            key,
            "count" | "rebuilt" | "total" | "placed" | "placements" | "empty" | "left" | "size"
        );
        if counts && (value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        match values.iter().find(|(name, _)| *name == key) {
            Some((_, seen)) if *seen != value => return None,
            Some(_) => {}
            None => values.push((key, value)),
        }
        rest = rest.get(end..)?;
        pattern = tail;
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

impl Words {
    fn chinese(&self) -> bool {
        self.lang == Lang::ZhCn
    }

    /// What goes between two sentences or clauses of one line.
    fn semicolon(&self) -> &'static str {
        match self.lang {
            Lang::ZhCn => "\u{ff1b}",
            Lang::Fr => "\u{a0}; ",
            _ => "; ",
        }
    }

    /// The translation of the whole of `source`, when it is an instance of the English of one
    /// of the ids starting with `prefix`; the most specific English wins.
    fn matched(&self, prefix: &str, source: &str) -> Option<String> {
        let mut ids: Vec<(&'static str, &'static str)> = catalogs()
            .english
            .iter()
            .filter(|(id, _)| id.starts_with(prefix))
            .map(|(id, english)| (id.as_str(), english.as_str()))
            .collect();
        ids.sort_by_key(|(_, english)| std::cmp::Reverse(english.len()));
        ids.into_iter()
            .find_map(|(id, english)| match take(english, source) {
                Some((values, "")) => Some(self.fill(id, &values)),
                _ => None,
            })
    }

    /// A message of the server's own. The API and the saved error keep its English.
    pub fn message(&self, source: &str) -> String {
        if self.lang == Lang::En {
            return source.to_owned();
        }
        self.matched("web.problem.", source)
            .unwrap_or_else(|| source.to_owned())
    }

    /// What a format converts, as `dutchman::formats::converts` words it.
    pub fn converts(&self, source: &'static str) -> String {
        self.matched("web.converts.", source)
            .unwrap_or_else(|| source.to_owned())
    }

    /// One note or reason of the converter's.
    fn sentence(&self, source: &str) -> String {
        let Some(language) = self.lang.note_language() else {
            return source.to_owned();
        };
        note_message(language, None, source)
            .or_else(|| self.matched("result.note_", source))
            .unwrap_or_else(|| source.to_owned())
    }

    /// The upload's plan, "2 assemblies, 1 part; converting assemblies with their parts".
    pub fn plan(&self, source: &str) -> String {
        if self.lang == Lang::En {
            return source.to_owned();
        }
        let part = |part: &str| {
            self.matched("web.plan.", part)
                .unwrap_or_else(|| part.to_owned())
        };
        let separator = if self.chinese() { "\u{3001}" } else { ", " };
        source
            .split("; ")
            .map(|clause| {
                clause
                    .split(", ")
                    .map(part)
                    .collect::<Vec<_>>()
                    .join(separator)
            })
            .collect::<Vec<_>>()
            .join(self.semicolon())
    }

    fn assembly_line(&self, line: &str) -> String {
        if self.lang == Lang::En {
            return line.to_owned();
        }
        if let Some(rest) = line.strip_prefix("  ") {
            if let Some(more) = self.matched("web.assembly.more", line) {
                return more;
            }
            // "  pin.ipt ×8: not found": the file stays, the reason is translated.
            return match rest.split_once(": ") {
                Some((file, reason)) => {
                    format!("  {file}{}{}", self.colon(), self.sentence(reason))
                }
                None => line.to_owned(),
            };
        }
        if line.starts_with("assembly: ") {
            return line
                .split("; ")
                .map(|clause| {
                    self.matched("web.assembly.", clause)
                        .unwrap_or_else(|| clause.to_owned())
                })
                .collect::<Vec<_>>()
                .join(self.semicolon());
        }
        self.sentence(line)
    }

    /// The first sentence of the presenter's outcome, with what follows it kept.
    fn head(&self, source: &str) -> Option<String> {
        let en = Self::english;
        for id in ["result.no_history", "result.board_converted"] {
            if let Some(rest) = source.strip_prefix(en(id)) {
                return Some(format!("{}{rest}", self.w(id)));
            }
        }
        for id in [
            "result.history_partial_reapplied",
            "result.history_partial",
            "result.history_partial_bare",
        ] {
            if let Some((values, rest)) = take(en(id), source) {
                return Some(format!("{}{rest}", self.fill(id, &values)));
            }
        }
        let why = |id: &'static str, rest: &str| {
            let reason = rest.strip_prefix(en(id))?.strip_prefix(": ")?;
            Some(format!("{}{}{reason}", self.w(id), self.colon()))
        };
        if let Some(translated) = why("result.no_history_head", source) {
            return Some(translated);
        }
        // The same outcome when the history check itself says why.
        if let Some((reason, after)) = source
            .strip_prefix(en("result.no_history_head"))
            .and_then(|rest| rest.strip_prefix(" (flattened: "))
            .and_then(|rest| rest.split_once(")."))
        {
            let head = self.w("result.no_history_head");
            return Some(format!("{head}{}{reason}.{after}", self.colon()));
        }
        if let Some(translated) = self.rest_imported(source) {
            return Some(translated);
        }
        let (history, rest) = source.split_once("; ")?;
        let history = [
            "result.history_head_reapplied",
            "result.history_head",
            "result.history_head_bare",
        ]
        .into_iter()
        .find_map(|id| match take(en(id), history) {
            Some((values, "")) => Some(self.fill(id, &values)),
            _ => None,
        })?;
        let check = [
            "result.checked_solidcraft",
            "result.checked_freecad",
            "result.unverified",
        ]
        .into_iter()
        .find_map(|id| {
            let after = rest.strip_prefix(en(id))?;
            Some(format!("{}{after}", self.w(id)))
        })
        .or_else(|| why("result.unverified_why", rest))
        .or_else(|| why("result.rebuild_differs", rest))?;
        Some(self.fill(
            "result.history_join",
            &[("history", &history), ("check", &check)],
        ))
    }

    /// "Features 1–7 are editable; from Hole 1 on, the part is one imported body." and its
    /// variants, with the part's name in front and the reason behind.
    fn rest_imported(&self, source: &str) -> Option<String> {
        for id in ["result.rest_none", "result.rest_one", "result.rest_many"] {
            let capital = Self::english(id);
            let mut chars = capital.chars();
            let small: String = chars
                .next()
                .map(|first| first.to_lowercase().chain(chars).collect())?;
            // Alone, the sentence starts with a capital; after a part's name it does not.
            let split = source.split_once(": ");
            let attempts = [
                (None, Some(source), capital),
                (
                    split.map(|(part, _)| part),
                    split.map(|(_, body)| body),
                    small.as_str(),
                ),
            ];
            for (part, body, template) in attempts {
                let Some((values, tail)) = body.and_then(|body| take(template, body)) else {
                    continue;
                };
                let from = values.iter().find(|(key, _)| *key == "from")?.1;
                let reason = tail
                    .strip_prefix(&format!(" {from}: "))
                    .filter(|reason| reason.ends_with('.'));
                if from.is_empty() || (!tail.is_empty() && reason.is_none()) {
                    continue;
                }
                let sentence = self.fill(id, &values);
                let gap = if self.chinese() { "" } else { " " };
                let tail = reason.map_or_else(String::new, |reason| {
                    format!("{gap}{from}{}{reason}", self.colon())
                });
                return Some(match part {
                    Some(part) => format!("{part}{}{sentence}{tail}", self.colon()),
                    None => format!("{sentence}{tail}"),
                });
            }
        }
        None
    }

    /// A converted file's outcome, `english` as the presenter built it from `report`.
    fn outcome(&self, report: &Value, english: &str) -> String {
        if self.lang == Lang::En {
            return english.to_owned();
        }
        if let Some(tools) = self.matched("web.tools_written", english) {
            return tools;
        }
        let mut text = english.to_owned();
        if let Some(board) = present::board_model_text(report) {
            let tr = |source: &str| {
                self.matched("board_models.", source)
                    .unwrap_or_else(|| source.to_owned())
            };
            if let Some(translated) = present::board_model_text_with(report, &tr) {
                text = text.replace(&board, &translated);
            }
        }
        if let Some(translated) = self.head(&text) {
            text = translated;
        }
        let retried = Self::english("result.retried_memory");
        self.put(&mut text, retried, self.w("result.retried_memory"));
        if let Some((english, translated)) = self.missing_geometry(report) {
            self.put(&mut text, &english, &translated);
        }
        // The notes the presenter put into the sentence.
        let string = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
        let rows = |pointer| {
            report
                .pointer(pointer)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        };
        let mut notes: Vec<String> = [
            json::missing_links_message(report),
            json::unplaced_message(report),
            string(report.pointer("/source_errors/message")),
            string(report.pointer("/verification/reason")),
        ]
        .into_iter()
        .flatten()
        .collect();
        notes.extend(
            rows("/losses")
                .filter_map(|loss| loss.get("message")?.as_str()?.strip_prefix("flattened: "))
                .map(str::to_owned),
        );
        notes.extend(rows("/history/features").filter_map(|f| string(f.get("reason"))));
        // A longer note first, so that one holding a shorter one is replaced whole.
        notes.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        notes.dedup();
        for note in notes.iter().filter(|note| !note.is_empty()) {
            self.put(&mut text, note, &self.sentence(note));
        }
        text
    }

    /// Replaces the converter's `english` in `text` with its translation. In Chinese the seams
    /// follow: a full stop after it is a Chinese one, and no space stays between it and a
    /// Chinese sentence beside it. The rest of `text`, names included, is left as it is.
    fn put(&self, text: &mut String, english: &str, translated: &str) {
        if translated == english {
            return;
        }
        if !self.chinese() {
            *text = text.replace(english, translated);
            return;
        }
        let mut pieces = text.split(english);
        let mut out = pieces.next().unwrap_or_default().to_owned();
        for after in pieces {
            if translated.starts_with(is_wide) {
                if let Some(before) = out.strip_suffix(' ') {
                    if before.ends_with(is_wide) {
                        out.pop();
                    }
                }
            }
            out.push_str(translated);
            // A reason arrives without its full stop, which the English around it adds.
            let after = match after.strip_prefix('.') {
                Some(rest) if rest.is_empty() || rest.starts_with(' ') => {
                    if !out.ends_with('\u{3002}') {
                        out.push('\u{3002}');
                    }
                    rest
                }
                _ => after,
            };
            let joins = out.ends_with(is_wide);
            out.push_str(
                after
                    .strip_prefix(' ')
                    .filter(|next| joins && next.starts_with(is_wide))
                    .unwrap_or(after),
            );
        }
        *text = out;
    }

    /// The missing geometry message and its translation. The report joins a sentence for each
    /// part, and then what else is left out, with spaces; each is translated on its own, so
    /// nothing of one part's sentence can move to another's.
    fn missing_geometry(&self, report: &Value) -> Option<(String, String)> {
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
            said.push(self.sentence(part));
        }
        // What follows the parts names nothing, so a full stop ends each sentence.
        said.extend(
            rest.split_inclusive(". ")
                .map(|more| self.sentence(more.trim_end())),
        );
        let mut joined = String::new();
        for sentence in said.iter().filter(|sentence| !sentence.is_empty()) {
            let seamless =
                self.chinese() && joined.ends_with(is_wide) && sentence.starts_with(is_wide);
            if !joined.is_empty() && !seamless {
                joined.push(' ');
            }
            joined.push_str(sentence);
        }
        Some((message, joined))
    }

    /// A loss's message, which may stand for several notes: "13 notes: …".
    fn loss_message(&self, message: &str) -> String {
        if self.lang == Lang::En {
            return message.to_owned();
        }
        match message.split_once(" notes: ") {
            Some((count, rest)) if count.bytes().all(|b| b.is_ascii_digit()) => self.fill(
                "web.notes_grouped",
                &[("count", count), ("message", &self.sentence(rest))],
            ),
            _ => self.sentence(message),
        }
    }

    fn loss(&self, (_, subject, message): &mut (String, String, String)) {
        if let Some(language) = self.lang.note_language() {
            // A decoder note's subject is its code, which stays as written.
            if !subject.contains('/') && !subject.is_empty() {
                *subject = note_subject(language, subject);
            }
        }
        *message = self.loss_message(message);
    }

    fn dm_text(&self, source: &str) -> String {
        if source == Self::english("web.drag_picked") {
            return self.w("web.drag_picked").to_owned();
        }
        self.matched("result.dm_", source)
            .unwrap_or_else(|| source.to_owned())
    }

    /// Puts `card`, built in English from `result`, in this language, and words the lines the
    /// page builds around it.
    pub(crate) fn card(&self, card: &mut Card, result: &Value) {
        if card.ok {
            card.outcome = self.outcome(result, &card.outcome);
        } else if let Some(message) = result.pointer("/error/message").and_then(Value::as_str) {
            let translated = self.sentence(message);
            if translated != message {
                card.outcome = capitalized(&translated);
            }
        } else {
            card.outcome = self.w("web.not_converted").to_owned();
        }
        for line in &mut card.assembly_lines {
            *line = self.assembly_line(line);
        }
        for (_, reason) in &mut card.blocked {
            *reason = self.sentence(reason);
        }
        card.losses.iter_mut().for_each(|loss| self.loss(loss));
        card.developer_details
            .iter_mut()
            .for_each(|loss| self.loss(loss));
        let separator = if self.chinese() { "\u{3001}" } else { ", " };
        card.loss_counts = card
            .loss_counts
            .split(", ")
            .map(|part| match part.split_once(' ') {
                Some((count, level)) => format!("{count} {}", self.level(level)),
                None => part.to_owned(),
            })
            .collect::<Vec<_>>()
            .join(separator);
        card.losses_summary = format!(
            "{}{}{}",
            self.w("result.losses"),
            self.colon(),
            card.loss_counts
        );
        card.developer_summary = format!(
            "{} ({})",
            self.w("result.developer"),
            card.developer_details.len()
        );
        card.blocked_summary = match card.blocked.len() {
            1 => self.w("web.blocked_one").to_owned(),
            count => self.fill("web.blocked_many", &[("count", &count.to_string())]),
        };
        card.stage_line = card
            .stage
            .as_deref()
            .map(|stage| fill(self.w("web.stage"), &[("stage", stage)]));
        card.download_label = card
            .download
            .as_ref()
            .map(|(name, _)| self.fill("web.download", &[("name", name)]))
            .unwrap_or_default();
        card.saved_line = card
            .saved
            .as_deref()
            .map(|path| self.fill("web.saved", &[("path", path)]));
        if let Some(error) = &mut card.save_error {
            *error = self.message(error);
        }
        if let Some(send) = &mut card.send {
            send.dm_text = self.dm_text(&send.dm_text);
        }
    }
}
