//! Where SolidCraft keeps the bodies it imported.
//!
//! SolidCraft stores an imported body even when its own check then refuses it, and later
//! openings take the stored body without that check. So its answer depends on what was opened
//! on the computer before. A conversion therefore gets a store of its own, empty at its start,
//! and the last look at the finished design one more ([`crate::SolidCraftEvaluator::first_opening`]).
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};
use std::process::Command;

/// The variable that names the folder of the store.
pub(crate) const VARIABLE: &str = "SOLIDCRAFT_IMPORT_CACHE_DIR";

/// The store of one conversion, removed with it. The process that supervises the conversion
/// owns it, so it also goes when the conversion crashes or is stopped.
#[derive(Debug)]
pub struct ConversionImports(tempfile::TempDir);

impl ConversionImports {
    pub fn new() -> std::io::Result<Self> {
        tempfile::Builder::new()
            .prefix("dutchman-imports-")
            .tempdir()
            .map(Self)
    }

    /// Every SolidCraft that `converter` starts uses this store.
    pub fn pass_on(&self, converter: &mut Command) {
        converter.env(VARIABLE, self.0.path());
    }
}

#[cfg(target_os = "linux")]
impl Drop for ConversionImports {
    fn drop(&mut self) {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        for folder in in_flatpaks(Path::new(&home), self.0.path()) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

/// A Flatpak doesn't see the temporary folder, so its store of the same name lies in its own
/// cache.
#[cfg(target_os = "linux")]
fn in_flatpak(home: &Path, id: &std::ffi::OsStr, store: &Path) -> Option<PathBuf> {
    let app = home.join(".var/app").join(id);
    Some(app.join("cache/dutchman").join(store.file_name()?))
}

/// The folders that `store` has in the caches of the Flatpaks.
#[cfg(target_os = "linux")]
fn in_flatpaks(home: &Path, store: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(home.join(".var/app"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|app| in_flatpak(home, &app.file_name(), store))
        .filter(|folder| folder.is_dir())
        .collect()
}

/// Gives the Flatpak SolidCraft of the launcher `cli` a store that it can see, when the
/// conversion has one and `command` names no other.
#[cfg(target_os = "linux")]
pub(crate) fn show_to_flatpak(cli: &Path, command: &mut Command) -> std::io::Result<()> {
    let Some(id) = crate::verify::flatpak_app_of(cli) else {
        return Ok(());
    };
    if command.get_envs().any(|(name, _)| name == VARIABLE) {
        return Ok(());
    }
    let folder = std::env::var_os(VARIABLE)
        .zip(std::env::var_os("HOME"))
        .and_then(|(store, home)| in_flatpak(Path::new(&home), id.as_ref(), Path::new(&store)));
    if let Some(folder) = folder {
        std::fs::create_dir_all(&folder)?;
        command.env(VARIABLE, folder);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn a_conversion_has_an_empty_store_of_its_own_that_goes_with_it() {
        let folders = [(); 2].map(|()| {
            let imports = ConversionImports::new().unwrap();
            let mut converter = dutchman_core::background_command("dutchman");
            imports.pass_on(&mut converter);
            let (name, folder) = converter.get_envs().next().unwrap();
            assert_eq!(name, VARIABLE);
            let folder = std::path::PathBuf::from(folder.unwrap());
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
            std::fs::write(folder.join("body"), "stored").unwrap();
            folder
        });
        assert_ne!(folders[0], folders[1]);
        assert!(folders.iter().all(|folder| !folder.exists()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_flatpak_has_the_store_in_its_own_cache() {
        let home = tempfile::tempdir().unwrap();
        let store = Path::new("/tmp/dutchman-imports-a");
        assert_eq!(in_flatpaks(home.path(), store), Vec::<PathBuf>::new());
        let own = in_flatpak(home.path(), "org.example.SolidCraft".as_ref(), store).unwrap();
        assert!(own.ends_with("org.example.SolidCraft/cache/dutchman/dutchman-imports-a"));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(home.path().join(".var/app/org.example.Other/cache")).unwrap();
        assert_eq!(in_flatpaks(home.path(), store), [own]);
    }
}
