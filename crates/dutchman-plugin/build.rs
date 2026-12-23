//! Takes the report sentences the desktop app already translates from its catalogs, so the
//! plugin says them the same way without a second copy, and without carrying whole catalogs.
use std::{collections::BTreeMap, env, error::Error, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let gui = root.join("../dutchman-gui/locales");
    let read = |path: PathBuf| -> Result<String, Box<dyn Error>> {
        println!("cargo:rerun-if-changed={}", path.display());
        Ok(fs::read_to_string(path)?)
    };
    let wanted = read(root.join("locales/report-en.txt"))?;
    let english: BTreeMap<String, String> = serde_json::from_str(&read(gui.join("en.json"))?)?;
    for tag in ["fr", "es", "pt-BR", "zh-CN"] {
        let translated: serde_json::Value =
            serde_json::from_str(&read(gui.join(format!("{tag}.json")))?)?;
        let mut rows = BTreeMap::new();
        for line in wanted.lines() {
            // Several ids can share one English; the result card's wording comes first.
            let mut ids: Vec<&String> = english
                .iter()
                .filter(|(_, text)| *text == line)
                .map(|(id, _)| id)
                .collect();
            ids.sort_by_key(|id| (!id.starts_with("result."), !id.contains("status_")));
            let found = ids.iter().find_map(|id| {
                let entry = translated.get(id.as_str())?;
                // A translation made from older English is not this sentence's.
                (entry.get("source")?.as_str()? == line)
                    .then(|| entry.get("text")?.as_str())
                    .flatten()
            });
            if let Some(text) = found {
                rows.insert(line, text.to_owned());
            }
        }
        let table: String = rows
            .iter()
            .map(|(english, text)| format!("{english}\t{text}\n"))
            .collect();
        fs::write(out.join(format!("app-{tag}.tsv")), table)?;
    }
    Ok(())
}
