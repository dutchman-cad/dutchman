use std::collections::BTreeSet;

use dutchman::present;
use dutchman_core::Format;
use serde_json::{json, Value};

use super::*;
use crate::report;

const OTHERS: [Lang; 5] = [Lang::De, Lang::Fr, Lang::Es, Lang::PtBr, Lang::ZhCn];

fn placeholders(text: &str) -> Vec<&str> {
    let mut names: Vec<&str> = text
        .split('{')
        .skip(1)
        .filter_map(|piece| piece.split_once('}').map(|(name, _)| name))
        .collect();
    names.sort_unstable();
    names
}

#[test]
fn the_browser_header_picks_the_best_supported_language() {
    for (header, lang) in [
        ("de-AT,de;q=0.9,en;q=0.8", Some(Lang::De)),
        ("DE", Some(Lang::De)),
        ("fr;q=0.5, es;q=0.9", Some(Lang::Es)),
        ("pt-PT, fr", Some(Lang::PtBr)),
        ("nl, de ; q=0.1", Some(Lang::De)),
        ("zh", Some(Lang::ZhCn)),
        ("zh-Hans-SG", Some(Lang::ZhCn)),
        ("zh-TW, fr;q=0.4", Some(Lang::Fr)),
        ("zh-Hant", None),
        ("*", Some(Lang::En)),
        ("nl, *;q=0.5, de;q=0.2", Some(Lang::En)),
        ("de;q=0, fr;q=0.001", Some(Lang::Fr)),
        ("de;q=1.000", Some(Lang::De)),
        ("", None),
        (",;,;;q=", None),
        ("de;q=2", None),
        ("de;q=1.001", None),
        ("de;q=0.1234", None),
        ("de;q=-1", None),
        ("de;q=abc", None),
        ("de;level=1", None),
        ("de;q=0.5;x=1", None),
        ("de\"><script>", None),
        ("../de", None),
        ("dé, \u{0}", None),
    ] {
        assert_eq!(accepted(header), lang, "{header:?}");
    }
    let long = format!("{}de", "nl,".repeat(MAX_ENTRIES));
    assert_eq!(accepted(&long), None);
}

#[test]
fn a_choice_on_the_page_is_read_from_the_query_and_the_cookie() {
    assert_eq!(chosen(Some("a=1&lang=fr")), Some(Lang::Fr));
    assert_eq!(chosen(Some("lang=pt-BR")), Some(Lang::PtBr));
    assert_eq!(chosen(Some("lang=%3Cscript%3E")), None);
    assert_eq!(chosen(Some("slang=fr")), None);
    assert_eq!(chosen(None), None);
    assert_eq!(remembered("a=b; dutchman_lang=zh-CN"), Some(Lang::ZhCn));
    assert_eq!(remembered("dutchman_lang=<x>"), None);
    assert_eq!(
        cookie(Lang::De, "/dutchman"),
        "dutchman_lang=de; Path=/dutchman/; Max-Age=31536000; SameSite=Lax; HttpOnly"
    );
}

#[test]
fn every_page_text_is_in_every_language_with_the_same_placeholders() {
    let english: BTreeMap<String, String> = serde_json::from_str(PAGES.0).unwrap();
    assert!(english.keys().all(|id| id.starts_with("web.")));
    for (lang, source) in OTHERS.into_iter().zip(PAGES.1) {
        let translated: BTreeMap<String, Value> = serde_json::from_str(source).unwrap();
        assert_eq!(
            translated.keys().collect::<Vec<_>>(),
            english.keys().collect::<Vec<_>>(),
            "{lang:?}"
        );
        for (id, entry) in &translated {
            assert_eq!(entry["source"].as_str(), Some(english[id].as_str()), "{id}");
            let text = entry["text"].as_str().unwrap();
            assert!(!text.is_empty() && !text.contains('<'), "{lang:?} {id}");
            assert_eq!(
                placeholders(text),
                placeholders(&english[id]),
                "{lang:?} {id}"
            );
        }
    }
}

/// The catalog ids written out in the templates and in this module's code.
fn used_ids() -> BTreeSet<&'static str> {
    let sources = [
        include_str!("../../templates/base.html"),
        include_str!("../../templates/index.html"),
        include_str!("../../templates/languages.html"),
        include_str!("../../templates/problem.html"),
        include_str!("../../templates/results.html"),
        include_str!("../../templates/working.html"),
        include_str!("../i18n.rs"),
        include_str!("words.rs"),
        include_str!("../lib.rs"),
    ];
    let prefixes = [
        "web.",
        "result.",
        "doctor.",
        "ui.",
        "report_github.",
        "board_models.",
    ];
    sources
        .into_iter()
        .flat_map(|source| source.split('"'))
        .filter(|word| {
            prefixes.iter().any(|prefix| word.starts_with(prefix))
                // A prefix that several ids share is not an id.
                && !word.ends_with(['.', '_'])
        })
        .collect()
}

#[test]
fn every_text_the_pages_use_is_translated() {
    let ids = used_ids();
    assert!(ids.len() > 40, "{ids:?}");
    for id in ids {
        assert!(catalogs().english.contains_key(id), "no English: {id}");
        for (lang, map) in OTHERS.into_iter().zip(&catalogs().translations) {
            assert!(map.contains_key(id), "{lang:?} lacks {id}");
        }
    }
}

#[test]
fn page_words_follow_the_converter() {
    let words = Words::new(Lang::De);
    for format in Format::ALL {
        let english = dutchman::formats::converts(format);
        assert_ne!(words.converts(english), english, "{english}");
    }
    assert_eq!(Words::default().w("web.send_intro"), present::SEND_INTRO);
    assert_eq!(Words::default().w("web.step_text"), present::SEND_STEP_TEXT);
    assert_eq!(
        Words::default().w("web.send_small_print"),
        present::SEND_SMALL_PRINT
    );
    assert_eq!(Words::default().w("web.send_copied"), present::SEND_COPIED);
    assert_eq!(
        Words::default().w("report_github.button"),
        present::REPORT_BUTTON
    );
    for (id, english) in [
        ("result.jointitle", present::SEND_JOIN_TITLE),
        ("result.joinbutton", present::SEND_JOIN_BUTTON),
        ("result.joinnote", present::SEND_JOIN_NOTE),
        ("result.dmtitle", present::SEND_DM_TITLE),
        ("result.dmbutton", present::SEND_DM_BUTTON),
        ("result.steptitle", present::SEND_STEP_TITLE),
    ] {
        assert_eq!(Words::default().w(id), english);
    }
}

/// The string literals of Rust source, with their escapes and line continuations resolved.
fn literals(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => while chars.next().is_some_and(|c| c != '\n') {},
            // A quote as a character, `'"'`, opens no string.
            '\'' if chars.peek() == Some(&'"') => {
                chars.next();
            }
            '"' => {
                let mut literal = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some('\n') => while chars.next_if(|c| c.is_whitespace()).is_some() {},
                            Some(escaped) => literal.push(escaped),
                            None => {}
                        },
                        other => literal.push(other),
                    }
                }
                found.push(literal);
            }
            _ => {}
        }
    }
    found
}

/// `text` with every `{…}` placeholder emptied, so two spellings of one sentence compare.
fn shape(text: &str) -> String {
    text.split('{')
        .enumerate()
        .map(|(index, piece)| match piece.split_once('}') {
            Some((_, rest)) if index > 0 => format!("{{}}{rest}"),
            _ => piece.to_owned(),
        })
        .collect()
}

/// A message's template must still be, whole, what the code that raises it writes.
#[test]
fn every_server_message_is_still_in_the_code() {
    let code: BTreeSet<String> = [
        include_str!("../lib.rs"),
        include_str!("../upload.rs"),
        include_str!("../save.rs"),
        include_str!("../../../dutchman-serve/src/upload.rs"),
        include_str!("../../../dutchman-solidcraft/src/verify.rs"),
    ]
    .into_iter()
    .flat_map(literals)
    .map(|literal| shape(&literal))
    .collect();
    let english: BTreeMap<String, String> = serde_json::from_str(PAGES.0).unwrap();
    for (id, text) in english
        .iter()
        .filter(|(id, _)| id.starts_with("web.problem."))
    {
        assert!(code.contains(&shape(text)), "{id}: {text}");
    }
    let words = Words::new(Lang::De);
    assert_eq!(
        words.message("parts.zip holds more than 5000 entries; zip a smaller folder"),
        "parts.zip enthält mehr als 5000 Einträge; packe einen kleineren Ordner"
    );
    assert_eq!(words.message("something new"), "something new");
}

fn card(lang: Lang, result: Value) -> report::Card {
    report::cards_in(&json!({ "results": [result] }), Words::new(lang)).remove(0)
}

#[test]
fn a_card_is_in_the_language_and_names_are_kept() {
    let result = json!({"ok": true, "input": {"path": "Lid {name}.f3d"}, "mode": "history",
        "history": {"mapped": 3, "total": 3}, "verification": {"status": "verified"},
        "output": {"format": "solidcraft/23", "path": "Lid.sc", "download": "jobs/j/files/Lid.sc"},
        "losses": [{"level": "Dropped", "subject": "sketch \"Sketch1\"",
                    "message": "sketch left out: loft is not mapped yet"}]});
    let english = card(Lang::En, result.clone());
    assert_eq!(
        english.outcome,
        "Editable history, 3 of 3 features rebuilt; verified in SolidCraft."
    );
    assert_eq!(english.losses_summary, "Losses: 1 Dropped");
    assert_eq!(english.download_label, "Download Lid.sc");
    let german = card(Lang::De, result.clone());
    assert_eq!(german.name, "Lid {name}.f3d");
    assert_eq!(
        german.outcome,
        "Bearbeitbarer Verlauf, 3 von 3 Features neu aufgebaut; in SolidCraft geprüft."
    );
    assert_eq!(german.losses_summary, "Verluste: 1 Weggelassen");
    assert_eq!(german.losses[0].0, "Dropped", "the level stays a code");
    assert_eq!(german.losses[0].1, "Skizze „Sketch1“");
    assert_eq!(german.download_label, "Lid.sc herunterladen");
    for lang in OTHERS {
        let card = card(lang, result.clone());
        assert_ne!(card.outcome, english.outcome, "{lang:?}");
        assert_ne!(card.losses[0].2, english.losses[0].2, "{lang:?}");
    }
}

#[test]
fn the_presenter_sentences_are_recognized() {
    let flattened = json!({"ok": true, "mode": "import",
        "verification": {"status": "flattened", "reason": "loft is not mapped yet"}});
    assert_eq!(
        card(Lang::De, flattened).outcome,
        "Geometrie ohne Verlauf: loft wird noch nicht übertragen."
    );
    let partial = json!({"ok": true, "mode": "partial_history",
        "history": {"mapped": 2, "total": 3}});
    assert_eq!(
        card(Lang::De, partial).outcome,
        "Teilweise bearbeitbarer Verlauf: 2 von 3 Features neu aufgebaut; der Rest ist ein \
         importierter Körper."
    );
    let stopped = json!({"ok": true, "mode": "partial_history", "history": {"features": [
        {"status": "mapped", "name": "Sketch1"},
        {"status": "blocked", "name": "Fillet1", "reason": "not mapped yet"}]}});
    let outcome = card(Lang::De, stopped).outcome;
    assert!(outcome.contains("importierter Körper"), "{outcome}");
    let unverified = json!({"ok": true, "mode": "history",
        "history": {"mapped": 1, "total": 1},
        "verification": {"status": "unverified", "reason": "a reason nobody listed"}});
    assert_eq!(
        card(Lang::De, unverified).outcome,
        "Bearbeitbarer Verlauf, 1 von 1 Features neu aufgebaut; ungeprüft: a reason nobody listed."
    );
}

#[test]
fn assembly_lines_and_the_plan_follow_the_language() {
    let result = json!({"ok": true, "completeness": {
        "placed": 67, "placed_empty": 13, "placements": 88,
        "left_out": [{"count": 8, "file": "pin.ipt", "reason": "not found"}]}});
    let card = card(Lang::De, result);
    assert_eq!(
        card.assembly_lines[0],
        "Baugruppe: 67 von 88 Platzierungen gesetzt; 13 leer platziert; 8 ausgelassen:"
    );
    assert!(card.assembly_lines[1].starts_with("  pin.ipt ×8: "));
    let plan = "2 assemblies, 1 part; converting assemblies with their parts";
    assert_eq!(Words::default().plan(plan), plan);
    assert_eq!(
        Words::new(Lang::De).plan(plan),
        "2 Baugruppen, 1 Teil; Baugruppen werden mit ihren Teilen konvertiert"
    );
}

#[test]
fn a_value_is_filled_once_and_chinese_takes_no_extra_space() {
    assert_eq!(
        fill("{a} and {b}", &[("a", "{b}"), ("b", "x")]),
        "{b} and x"
    );
    assert_eq!(fill("下载 {name}", &[("name", "零件")]), "下载零件");
    assert_eq!(fill("下载 {name}", &[("name", "a.sc")]), "下载 a.sc");
}

#[test]
fn chinese_reasons_end_in_a_chinese_stop_and_names_keep_their_spaces() {
    let flattened = json!({"ok": true, "mode": "import",
        "verification": {"status": "flattened", "reason": "loft is not mapped yet"}});
    assert_eq!(
        card(Lang::ZhCn, flattened).outcome,
        "无历史的几何体：暂未支持映射 loft。"
    );
    let stopped = json!({"ok": true, "mode": "partial_history", "history": {"features": [
        {"status": "mapped", "name": "支架 左: 草图 一"},
        {"status": "blocked", "name": "支架 左: 圆角 二", "reason": "loft is not mapped yet"}]}});
    let outcome = card(Lang::ZhCn, stopped).outcome;
    assert!(outcome.starts_with("支架 左："), "{outcome}");
    assert!(outcome.contains("圆角 二"), "{outcome}");
    assert!(!outcome.ends_with('.'), "{outcome}");
}

#[test]
fn everything_missing_from_the_geometry_is_translated() {
    let parts = [
        "2 of 8 faces are missing from \"支架 左\".",
        "1 of 4 faces is missing from \"Base\".",
    ];
    let message = format!("{} {} 1 more part is incomplete.", parts[0], parts[1]);
    let result = json!({"ok": true, "mode": "import", "missing_geometry": {
        "message": message, "parts": [{"message": parts[0]}, {"message": parts[1]}]}});
    let german = card(Lang::De, result.clone()).outcome;
    assert!(
        german.ends_with("1 weiteres Teil ist unvollständig."),
        "{german}"
    );
    let chinese = card(Lang::ZhCn, result).outcome;
    assert!(chinese.contains("\"支架 左\""), "{chinese}");
    assert!(!chinese.contains("more part"), "{chinese}");
    assert!(!chinese.contains("。 "), "{chinese}");
}
