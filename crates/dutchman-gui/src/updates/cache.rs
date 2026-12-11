use crate::i18n::Text;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::Path,
};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub body: Vec<u8>,
    pub etag: Option<String>,
    pub checked: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cache {
    schema: u32,
    #[serde(skip)]
    pub(crate) generation: u64,
    entries: BTreeMap<String, BTreeMap<String, Entry>>,
    #[serde(default)]
    pub due: BTreeMap<String, u64>,
    #[serde(default)]
    pub errors: BTreeMap<String, String>,
}
impl Default for Cache {
    fn default() -> Self {
        Self {
            schema: 1,
            generation: 0,
            due: BTreeMap::new(),
            errors: BTreeMap::new(),
            entries: BTreeMap::new(),
        }
    }
}
impl Cache {
    pub fn migrate_policy(&mut self, legacy: &serde_json::Value) -> Result<(), String> {
        if let Some(text) = legacy.get("text").and_then(|v| v.as_str()) {
            dutchman::report_policy::ReportPolicy::parse(text)?;
            self.put(
                "policy",
                dutchman::report_policy::REFRESH_URL,
                text.as_bytes().to_vec(),
                legacy
                    .get("etag")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
                0,
            );
            if let Some(next) = legacy.get("next").and_then(|v| v.as_u64()) {
                self.due.insert("policy".into(), next);
            }
        }
        Ok(())
    }
    pub fn get(&self, source: &str, endpoint: &str) -> Option<&Entry> {
        self.entries.get(source)?.get(endpoint)
    }
    pub fn put(
        &mut self,
        source: &str,
        endpoint: &str,
        body: Vec<u8>,
        etag: Option<String>,
        checked: u64,
    ) {
        self.entries.entry(source.into()).or_default().insert(
            endpoint.into(),
            Entry {
                body,
                etag,
                checked,
            },
        );
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(8 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("Update cache is too large. Remove it and try again.".into());
        }
        let cache: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if cache.schema != 1 {
            return Err("This update cache version is not supported yet.".into());
        }
        Ok(cache)
    }
    /// Only the GUI's per-user cache directory is allowlisted: update data is not a design output.
    pub fn save(&self, directory: &Path) -> Result<(), String> {
        write_state(directory, "combined-v1.json", self)
    }
}
/// Allow only the app-owned update state files; neither path is a design output.
pub(crate) fn write_state(
    directory: &Path,
    name: &str,
    value: &impl Serialize,
) -> Result<(), String> {
    if !matches!(name, "combined-v1.json" | "preferences-v1.json") {
        return Err(super::say(Text::UpdatesStateFileUnsupported, &[]));
    }
    let allowed = eframe::storage_dir(crate::APP_ID)
        .ok_or_else(|| super::say(Text::UpdatesCacheFolderUnavailable, &[]))?
        .join("updates");
    if directory != allowed {
        return Err(super::say(Text::UpdatesCacheFolderChoose, &[]));
    }
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut temp, value).map_err(|e| e.to_string())?;
    temp.flush().map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(directory.join(name))
        .map_err(|e| e.to_string())?;
    Ok(())
}
