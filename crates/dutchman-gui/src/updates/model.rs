use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    App { method: AppMethod, releases: String },
    Releases(String),
    Install { url: String, sha256: String },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppMethod {
    Download,
    Homebrew,
    Scoop,
    AppImage,
    Msi,
    Zip,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub item: String,
    pub installed: String,
    pub version: String,
    pub summary: String,
    pub action: Action,
}
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// Native platform unless a synthetic preview explicitly selects another platform.
    pub fusion_supported: Option<bool>,
    pub installed: BTreeMap<String, String>,
    pub electronics: Option<crate::module_update::Installed>,
    pub module_updated: Option<String>,
    pub generation: u64,
    pub offers: BTreeMap<String, Offer>,
    pub errors: BTreeMap<String, String>,
    pub silent: BTreeMap<String, Vec<u8>>,
}
impl Snapshot {
    pub fn applicable(&self, id: &str) -> bool {
        id != "fusion"
            || self
                .fusion_supported
                .unwrap_or(cfg!(any(target_os = "windows", target_os = "macos")))
    }
    pub fn installed(&self, id: &str) -> &str {
        self.offers
            .get(id)
            .map(|offer| offer.installed.as_str())
            .or_else(|| self.installed.get(id).map(String::as_str))
            .or_else(|| {
                (id == "electronics")
                    .then(|| self.electronics.as_ref().map(|v| v.version()))
                    .flatten()
            })
            .filter(|version| !version.is_empty())
            .unwrap_or(if id == "app" {
                env!("CARGO_PKG_VERSION")
            } else {
                "—"
            })
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preferences {
    pub automatic: bool,
    skipped: BTreeSet<(String, String)>,
    reminders: BTreeMap<String, BTreeMap<String, u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    legacy_app_reminder: Option<u64>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            automatic: true,
            skipped: BTreeSet::new(),
            reminders: BTreeMap::new(),
            legacy_app_reminder: None,
        }
    }
}
impl Preferences {
    /// Old settings stored only a deadline; bind it once an available version is known.
    pub(crate) fn bind_legacy_app_reminder(&mut self, version: &str) {
        if let Some(until) = self.legacy_app_reminder.take() {
            self.reminders
                .entry("app".into())
                .or_default()
                .insert(version.into(), until);
        }
    }
    pub fn save(&self, directory: &std::path::Path) -> Result<(), String> {
        super::cache::write_state(
            directory,
            "preferences-v1.json",
            &serde_json::json!({"schema":1,"preferences":self}),
        )
    }
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 65536 {
            return Err("Update preferences are too large. Remove them and try again.".into());
        }
        let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if value.get("schema").and_then(|v| v.as_u64()) != Some(1) {
            return Err("This update preferences version is not supported yet.".into());
        }
        serde_json::from_value(
            value
                .get("preferences")
                .cloned()
                .ok_or("Update preferences could not be read.")?,
        )
        .map_err(|e| e.to_string())
    }
    pub fn is_skipped(&self, item: &str, version: &str) -> bool {
        self.skipped.contains(&(item.into(), version.into()))
    }
    pub fn skip(&mut self, item: &str, version: &str) {
        self.skipped.insert((item.into(), version.into()));
    }
    pub fn remind(&mut self, item: &str, version: &str, now: u64) {
        self.reminders
            .entry(item.into())
            .or_default()
            .insert(version.into(), now.saturating_add(3 * 86400));
    }
    pub fn eligible(&self, item: &str, version: &str, now: u64) -> bool {
        !self.skipped.contains(&(item.into(), version.into()))
            && self
                .reminders
                .get(item)
                .and_then(|v| v.get(version))
                .is_none_or(|until| now >= *until)
    }
    pub fn migrate(legacy: &serde_json::Value, app_version: &str) -> Self {
        let mut result = Self {
            automatic: legacy
                .get("automatic")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            ..Self::default()
        };
        if let Some(v) = legacy
            .get("skipped")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            result.skip("app", v);
        }
        if let Some(until) = legacy.get("remind_at").and_then(|v| v.as_u64()) {
            result.legacy_app_reminder = Some(until);
            result
                .reminders
                .entry("app".into())
                .or_default()
                .insert(app_version.into(), until);
        }
        result
    }
}
pub fn version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut part = || {
        let s = parts.next()?;
        if s.is_empty()
            || !s.bytes().all(|b| b.is_ascii_digit())
            || (s.len() > 1 && s.starts_with('0'))
        {
            return None;
        }
        s.parse().ok()
    };
    let v = (part()?, part()?, part()?);
    parts.next().is_none().then_some(v)
}

/// Compare installed development builds by their numeric release, without offering a downgrade.
pub fn installed_version(text: &str) -> Option<(u64, u64, u64)> {
    version(text.split(['-', '+']).next().unwrap_or(text))
}

/// A stable release supersedes a prerelease of the same numeric version.
pub fn newer(candidate: &str, installed: &str) -> bool {
    let Some(next) = version(candidate) else {
        return false;
    };
    let Some(current) = installed_version(installed) else {
        return installed.is_empty();
    };
    next > current
        || (next == current && installed.split('+').next().is_some_and(|v| v.contains('-')))
}

/// Longest first paragraph that is shown whole.
const SHORT_PARAGRAPH: usize = 320;

/// The sentence(s) a window shows for release notes: the first sentence, or the whole first
/// paragraph when that is short. It always ends where a sentence ends; nothing is cut.
pub fn summary(notes: &str) -> String {
    let mut paragraph = String::new();
    for line in notes.lines().map(str::trim) {
        let line = line.trim_start_matches(['#', '*', '-', '>']).trim();
        if line.is_empty() || line.chars().all(|c| matches!(c, '=' | '_')) {
            if paragraph.is_empty() {
                continue;
            }
            break;
        }
        if !paragraph.is_empty() {
            paragraph.push(' ');
        }
        paragraph.push_str(line);
    }
    if paragraph.chars().count() <= SHORT_PARAGRAPH {
        return paragraph;
    }
    let chars: Vec<(usize, char)> = paragraph.char_indices().collect();
    for (i, &(at, c)) in chars.iter().enumerate() {
        if matches!(c, '.' | '!' | '?' | '。')
            && chars
                .get(i + 1)
                .is_none_or(|&(_, next)| next.is_whitespace())
        {
            return paragraph[..at + c.len_utf8()].to_owned();
        }
    }
    paragraph
}

#[cfg(test)]
mod summary_tests {
    use super::summary;
    #[test]
    fn short_paragraph_is_whole_and_long_one_stops_at_its_first_sentence() {
        assert_eq!(
            summary("\n# Title\nOne. Two.\nThree.\n\nMore."),
            "Title One. Two. Three."
        );
        assert_eq!(summary("Keep v0.4.0 names."), "Keep v0.4.0 names.");
        let long = format!("First sentence here. {}", "Filler words. ".repeat(40));
        assert_eq!(summary(&long), "First sentence here.");
        let unfinished = "word ".repeat(80);
        assert_eq!(summary(&unfinished), unfinished.trim_end());
        assert_eq!(summary(" \n "), "");
    }
}
