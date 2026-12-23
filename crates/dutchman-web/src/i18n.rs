//! The pages in the desktop app's languages.
//!
//! The server picks a language for each request: `?lang=`, then the cookie that choice left,
//! then the browser's `Accept-Language`, else English. Words the desktop app already has come
//! from its catalogs, built into this program without depending on the app; the pages' own words
//! are in `locales/`. Both follow one rule: a translation is used only while the English it was
//! made from is still the English. Every translation is plain text, which the templates escape.
//! [`words`] translates what the converter wrote.

mod words;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use dutchman_core::NoteLanguage;
use serde_json::Value;

/// The cookie that keeps the language chosen on the page.
const COOKIE: &str = "dutchman_lang";

/// The most `Accept-Language` entries read.
const MAX_ENTRIES: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lang {
    #[default]
    En,
    De,
    Fr,
    Es,
    PtBr,
    ZhCn,
}

impl Lang {
    pub const ALL: [Lang; 6] = [
        Lang::En,
        Lang::De,
        Lang::Fr,
        Lang::Es,
        Lang::PtBr,
        Lang::ZhCn,
    ];

    pub fn tag(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::PtBr => "pt-BR",
            Lang::ZhCn => "zh-CN",
        }
    }

    /// The language's name in itself.
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::De => "Deutsch",
            Lang::Fr => "Français",
            Lang::Es => "Español",
            Lang::PtBr => "Português (Brasil)",
            Lang::ZhCn => "简体中文",
        }
    }

    /// The desktop app's rules for a tag: the region does not matter, except that a tag for
    /// Traditional Chinese selects nothing.
    pub fn from_tag(tag: &str) -> Option<Lang> {
        let tag = tag.split(['.', '@']).next()?;
        let mut subtags = tag.split(['-', '_']);
        let language = subtags.next()?;
        if language.eq_ignore_ascii_case("zh") {
            let rest: Vec<&str> = subtags.collect();
            let has = |name: &str| rest.iter().any(|tag| tag.eq_ignore_ascii_case(name));
            if has("Hant") || (!has("Hans") && (has("TW") || has("HK") || has("MO"))) {
                return None;
            }
        }
        Lang::ALL.into_iter().find(|lang| {
            let own = lang.tag().split('-').next().unwrap_or_default();
            own.eq_ignore_ascii_case(language)
        })
    }

    fn note_language(self) -> Option<NoteLanguage> {
        match self {
            Lang::En => None,
            Lang::De => Some(NoteLanguage::De),
            Lang::Fr => Some(NoteLanguage::Fr),
            Lang::Es => Some(NoteLanguage::Es),
            Lang::PtBr => Some(NoteLanguage::PtBr),
            Lang::ZhCn => Some(NoteLanguage::ZhCn),
        }
    }
}

/// The language of an `Accept-Language` value: the supported tag with the highest quality, the
/// earlier one on a tie. `*` stands for English. Entries that are not a tag with an optional
/// quality, and those with quality 0, are ignored.
pub fn accepted(header: &str) -> Option<Lang> {
    let mut best: Option<(u16, Lang)> = None;
    for entry in header.split(',').take(MAX_ENTRIES) {
        let mut pieces = entry.split(';');
        let tag = pieces.next().unwrap_or_default().trim();
        let quality = match pieces.next() {
            None => Some(1000),
            Some(value) => quality(value),
        };
        let Some(quality) = quality.filter(|q| *q > 0 && pieces.next().is_none()) else {
            continue;
        };
        let plain = tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        let lang = if tag == "*" {
            Some(Lang::En)
        } else if plain {
            Lang::from_tag(tag)
        } else {
            None
        };
        if let Some(lang) = lang {
            if best.is_none_or(|(seen, _)| quality > seen) {
                best = Some((quality, lang));
            }
        }
    }
    best.map(|(_, lang)| lang)
}

/// `q=0.8` in thousandths, as HTTP writes it: 0 or 1 with at most three decimals.
fn quality(parameter: &str) -> Option<u16> {
    let (name, value) = parameter.trim().split_once('=')?;
    if !name.trim().eq_ignore_ascii_case("q") {
        return None;
    }
    let value = value.trim();
    let (whole, decimals) = value.split_once('.').unwrap_or((value, ""));
    if decimals.len() > 3 || !decimals.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let thousandths: u16 = format!("{decimals:0<3}").parse().ok()?;
    match whole {
        "0" => Some(thousandths),
        "1" if thousandths == 0 => Some(1000),
        _ => None,
    }
}

/// The language chosen on the page: `lang=` in the request's query.
pub fn chosen(query: Option<&str>) -> Option<Lang> {
    query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("lang="))
        .and_then(Lang::from_tag)
}

/// The language an earlier choice left in a `Cookie` value.
pub fn remembered(cookies: &str) -> Option<Lang> {
    cookies.split(';').find_map(|cookie| {
        let (name, value) = cookie.trim().split_once('=')?;
        (name == COOKIE).then(|| Lang::from_tag(value)).flatten()
    })
}

/// The `Set-Cookie` value that keeps `lang` for the pages under `base`, a checked base path.
pub fn cookie(lang: Lang, base: &str) -> String {
    format!(
        "{COOKIE}={}; Path={base}/; Max-Age=31536000; SameSite=Lax; HttpOnly",
        lang.tag()
    )
}

/// The built-in catalogs of one program: the English, then each other language's translations.
type Sources = (&'static str, [&'static str; 5]);

const DESKTOP: Sources = (
    include_str!("../../dutchman-gui/locales/en.json"),
    [
        include_str!("../../dutchman-gui/locales/de.json"),
        include_str!("../../dutchman-gui/locales/fr.json"),
        include_str!("../../dutchman-gui/locales/es.json"),
        include_str!("../../dutchman-gui/locales/pt-BR.json"),
        include_str!("../../dutchman-gui/locales/zh-CN.json"),
    ],
);

const PAGES: Sources = (
    include_str!("../locales/en.json"),
    [
        include_str!("../locales/de.json"),
        include_str!("../locales/fr.json"),
        include_str!("../locales/es.json"),
        include_str!("../locales/pt-BR.json"),
        include_str!("../locales/zh-CN.json"),
    ],
);

struct Catalogs {
    english: BTreeMap<String, String>,
    /// In the order of [`Lang::ALL`] after English.
    translations: [BTreeMap<String, String>; 5],
}

fn catalogs() -> &'static Catalogs {
    static CATALOGS: OnceLock<Catalogs> = OnceLock::new();
    CATALOGS.get_or_init(|| {
        let mut catalogs = Catalogs {
            english: BTreeMap::new(),
            translations: Default::default(),
        };
        // The tests read every catalog, so none fails to parse in a built program.
        for (english, translated) in [DESKTOP, PAGES] {
            let english: BTreeMap<String, String> =
                serde_json::from_str(english).unwrap_or_default();
            for (map, source) in catalogs.translations.iter_mut().zip(translated) {
                let entries: BTreeMap<String, Value> =
                    serde_json::from_str(source).unwrap_or_default();
                for (id, entry) in entries {
                    let current = entry.get("source").and_then(Value::as_str)
                        == english.get(&id).map(String::as_str);
                    if let Some(text) = entry.get("text").and_then(Value::as_str) {
                        if current {
                            map.insert(id, text.to_owned());
                        }
                    }
                }
            }
            catalogs.english.extend(english);
        }
        catalogs
    })
}

/// One language choice on the page.
pub struct Choice {
    pub tag: &'static str,
    pub name: &'static str,
    pub current: bool,
}

/// The words of one request's language.
#[derive(Clone, Copy, Debug, Default)]
pub struct Words {
    pub lang: Lang,
}

impl Words {
    pub fn new(lang: Lang) -> Self {
        Words { lang }
    }

    /// The `lang` attribute of the page.
    pub fn tag(&self) -> &'static str {
        self.lang.tag()
    }

    pub fn languages(&self) -> Vec<Choice> {
        Lang::ALL
            .into_iter()
            .map(|lang| Choice {
                tag: lang.tag(),
                name: lang.name(),
                current: lang == self.lang,
            })
            .collect()
    }

    /// The English of `id`, or `id` itself when no catalog has it.
    fn english(id: &'static str) -> &'static str {
        catalogs().english.get(id).map_or(id, String::as_str)
    }

    /// The text of `id`, in English when it has no current translation.
    pub fn w(&self, id: &'static str) -> &'static str {
        let index = Lang::ALL.iter().position(|lang| *lang == self.lang);
        index
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| catalogs().translations.get(index))
            .and_then(|map| map.get(id))
            .map_or_else(|| Self::english(id), String::as_str)
    }

    /// The text of `id` with its `{name}` placeholders filled in.
    pub fn fill(&self, id: &'static str, values: &[(&str, &str)]) -> String {
        fill(self.w(id), values)
    }

    pub fn colon(&self) -> &'static str {
        self.lang.note_language().map_or(": ", NoteLanguage::colon)
    }

    /// A loss level's word. The level itself stays the report's code.
    pub fn level<'a>(&self, level: &'a str) -> &'a str {
        match level {
            "Info" => self.w("result.info"),
            "Degraded" => self.w("result.degraded"),
            "Dropped" => self.w("result.dropped"),
            _ => level,
        }
    }
}

fn is_wide(c: char) -> bool {
    matches!(
        c,
        '\u{3000}'..='\u{303f}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ff00}'..='\u{ff60}'
    )
}

/// The desktop app's placeholder rule: each `{name}` is filled once, so a value holding braces
/// is shown as it is, and Chinese takes no space beside a value that is itself Chinese.
fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((name, tail)) = after.split_once('}') else {
            out.push('{');
            out.push_str(after);
            return out;
        };
        rest = tail;
        match values.iter().find(|(key, _)| *key == name) {
            Some((_, value)) => {
                if value.starts_with(is_wide)
                    && out
                        .strip_suffix(' ')
                        .is_some_and(|before| before.ends_with(is_wide))
                {
                    out.pop();
                }
                out.push_str(value);
                if value.ends_with(is_wide) {
                    if let Some(after) = tail.strip_prefix(' ').filter(|a| a.starts_with(is_wide)) {
                        rest = after;
                    }
                }
            }
            None => {
                out.push('{');
                out.push_str(name);
                out.push('}');
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests;
