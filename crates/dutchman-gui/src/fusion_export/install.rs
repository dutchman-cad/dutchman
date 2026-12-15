//! Finding a Fusion exporter add-in that is already in Fusion's Add-Ins folder. Dutchman does
//! not install the exporter: CAD Lifeboat does that. An exporter the person put there by hand
//! is still found and used, whatever its version.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The add-in's folder name.
pub const ADDIN: &str = "FusionBulkExport";

/// Fusion's AddIns folder for this person.
pub fn addins_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
    };
    if cfg!(target_os = "macos") {
        var("HOME").map(|home| {
            home.join("Library/Application Support/Autodesk/Autodesk Fusion 360/API/AddIns")
        })
    } else if cfg!(windows) {
        var("APPDATA").map(|dir| dir.join(r"Autodesk\Autodesk Fusion 360\API\AddIns"))
    } else {
        None
    }
}

/// Version of the add-in installed in `addins` (its `install-stamp.json`, else its manifest).
pub fn installed_version(addins: &Path) -> Option<String> {
    let folder = addins.join(ADDIN);
    for file in ["install-stamp.json", "FusionBulkExport.manifest"] {
        let version = std::fs::read_to_string(folder.join(file))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("version")?.as_str().map(str::to_owned));
        if version.is_some() {
            return version;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plant(addins: &Path, file: &str, body: &str) {
        let folder = addins.join(ADDIN);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(file), body).unwrap();
    }

    #[test]
    fn a_hand_installed_exporter_is_found_by_its_stamp_or_its_manifest() {
        let addins = tempfile::tempdir().unwrap();
        assert_eq!(installed_version(addins.path()), None);
        plant(
            addins.path(),
            "FusionBulkExport.manifest",
            r#"{"version":"0.3.5"}"#,
        );
        assert_eq!(installed_version(addins.path()).as_deref(), Some("0.3.5"));
        plant(
            addins.path(),
            "install-stamp.json",
            r#"{"version":"0.4.2"}"#,
        );
        assert_eq!(installed_version(addins.path()).as_deref(), Some("0.4.2"));
    }

    #[test]
    fn an_unreadable_stamp_is_not_a_version() {
        let addins = tempfile::tempdir().unwrap();
        plant(addins.path(), "install-stamp.json", "not json");
        assert_eq!(installed_version(addins.path()), None);
    }
}
