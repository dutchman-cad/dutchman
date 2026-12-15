//! Keep README format claims and published download links in sync with their sources.

use std::path::Path;

#[test]
fn the_readmes_formats_match_the_json_catalog() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .args(["formats", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let catalog: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let formats = catalog["formats"].as_array().unwrap();
    let readme = include_str!("../../../README.md");
    let table = readme
        .split_once("<!-- formats: generated from dutchman formats --markdown -->")
        .unwrap()
        .1
        .split_once("<!-- /formats -->")
        .unwrap()
        .0;
    let mut documented = std::collections::BTreeSet::new();
    for line in table.lines().filter(|line| line.starts_with("| ")) {
        let cells: Vec<_> = line.split('|').map(str::trim).collect();
        let name = cells[1];
        if name == "Format" {
            continue;
        }
        // A suffix alone cannot distinguish Creo, NX, and unidentified .prt files.
        let catalog_name = if name == "Unidentified part (Creo or NX)" {
            "Creo or NX part"
        } else {
            name
        };
        let matches: Vec<_> = formats
            .iter()
            .filter(|row| {
                row["name"]
                    .as_str()
                    .unwrap()
                    .split_once(" (")
                    .unwrap()
                    .0
                    == catalog_name
            })
            .collect();
        assert_eq!(matches.len(), 1, "README format {name:?} needs a JSON entry");
        let row = matches[0];
        let extension = format!("`.{}`", row["extension"].as_str().unwrap());
        assert!(
            cells[2].split(", ").any(|file| file == extension),
            "README format {name:?} must list {extension}"
        );
        let id = row["id"].as_str().unwrap();
        assert!(documented.insert(id), "README repeats format {id}");
    }
    let advertised: std::collections::BTreeSet<_> = formats
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        documented, advertised,
        "README and dutchman formats --json must list the same format ids"
    );
}

#[test]
fn the_readme_links_the_latest_published_downloads() {
    let readme =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../README.md"))
            .unwrap();
    let start = readme.find("<!-- downloads -->").unwrap();
    let end = readme.find("<!-- /downloads -->").unwrap();
    let table = readme.get(start..end).unwrap();
    assert!(
        !table.contains("/releases/download/v"),
        "README's downloads name a version; run scripts/downloads.py latest README.md"
    );
    for target in [
        "macos-universal.dmg",
        "macos-universal.tar.gz",
        "x86_64-pc-windows-msvc.msi",
        "x86_64-pc-windows-msvc.zip",
        "x86_64-unknown-linux-gnu.tar.gz",
        "aarch64-unknown-linux-gnu.tar.gz",
    ] {
        let url = format!(
            "https://github.com/dutchman-cad/dutchman/releases/latest/download/dutchman-{target}"
        );
        assert!(
            table.contains(&format!("({url})")) && table.contains(&format!("({url}.sha256)")),
            "README's downloads do not link {url}; run scripts/downloads.py latest README.md"
        );
    }
}

#[test]
fn the_readmes_format_table_matches_the_command() {
    let readme = include_str!("../../../README.md");
    let table = readme
        .split_once("<!-- formats: generated from dutchman formats --markdown -->")
        .unwrap()
        .1
        .split_once("<!-- /formats -->")
        .unwrap()
        .0;
    // Ignore padding, and the FreeCAD row in a build without FreeCAD.
    let rows = |text: &str| {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .filter(|line| cfg!(feature = "freecad") || !line.starts_with("| FreeCAD document |"))
            .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(table),
        rows(&dutchman::formats::markdown()),
        "Update README's formats table: dutchman formats --markdown"
    );
}

#[test]
fn macos_installation_has_complete_archive_steps_and_current_dmg_links() {
    let install = include_str!("../../../docs/install.md");
    for step in [
        "releases/latest/download",
        "curl -fLO \"$base/dutchman-macos-universal.tar.gz\"",
        "curl -fLO \"$base/dutchman-macos-universal.tar.gz.sha256\"",
        "shasum -a 256 -c dutchman-macos-universal.tar.gz.sha256",
        "tar xzf dutchman-macos-universal.tar.gz",
        "cp -R . \"$HOME/.local/lib/dutchman/\"",
        "for program in dutchman dutchman-mcp dutchman-gui; do",
        "ln -sfn \"$HOME/.local/lib/dutchman/$program\"",
        "xattr -dr com.apple.quarantine . 2>/dev/null || true",
        "dutchman --version",
    ] {
        assert!(install.contains(step), "missing macOS step: {step}");
    }
    let dmg = include_str!("../../../scripts/macos-dmg.sh");
    assert!(dmg.contains("docs/install.md#opening-the-app-the-first-time"));
    assert!(dmg.contains("docs/command-line.md"));
    assert!(!dmg.contains("docs/guide.md"));
    assert!(dmg.contains("2>/dev/null || true"));
}
