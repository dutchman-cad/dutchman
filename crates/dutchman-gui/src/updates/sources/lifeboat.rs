//! The CAD Lifeboat app: its version, availability and release notes come from its own GitHub
//! releases. The app installs and updates its Fusion add-in itself, so Dutchman never does.
use crate::updates::{
    model::{newer, version, Action, Offer},
    source::{Checked, Context, Source},
};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const LATEST: &str = "https://api.github.com/repos/cad-lifeboat/lifeboat/releases/latest";
/// Every download of the app's releases starts here; nothing else is installed.
pub(crate) const DOWNLOADS: &str = "https://github.com/cad-lifeboat/lifeboat/releases/download/";

/// How the installed copy got onto the computer, which decides the installer to offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Package {
    Msi,
    Setup,
    Dmg,
    Deb,
    AppImage(PathBuf),
}
impl Package {
    /// The release file for this kind of installation, as the app's release workflow names it.
    fn asset(&self, version: &str) -> String {
        let suffix = match self {
            Package::Msi => "x64_en-US.msi",
            Package::Setup => "x64-setup.exe",
            Package::Dmg => "universal.dmg",
            Package::Deb => "amd64.deb",
            Package::AppImage(_) => "amd64.AppImage",
        };
        format!("CAD.Lifeboat_{version}_{suffix}")
    }
}

/// The installed app. `version` is empty when the app is there but records no readable version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub version: String,
    pub package: Package,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
}
#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}
fn release(bytes: &[u8]) -> Result<Release, String> {
    let r: Release = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if !r.tag_name.starts_with('v')
        || version(&r.tag_name).is_none()
        || r.draft
        || r.prerelease
        || r.assets.len() > 64
    {
        return Err("This CAD Lifeboat release is not supported yet.".into());
    }
    Ok(r)
}

/// The checksum SHA256SUMS lists for `name` (`<hash>  <file>` per line).
pub(crate) fn checksum(sums: &[u8], name: &str) -> Option<String> {
    let text = std::str::from_utf8(sums).ok()?;
    text.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let hash = fields.next()?;
        let file = fields.next()?.trim_start_matches('*');
        (fields.next().is_none()
            && file == name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
    })
}

pub struct Lifeboat {
    /// None when the app is not installed: there is then no row at all.
    pub found: Option<Found>,
}
impl Lifeboat {
    pub fn detect() -> Self {
        Self { found: detect() }
    }
}
impl Source for Lifeboat {
    fn id(&self) -> &'static str {
        "lifeboat"
    }
    fn check(&self, c: &Context) -> Result<Checked, String> {
        let Some(found) = &self.found else {
            return Ok(Checked::Current);
        };
        // An installed copy that records no version can be listed but never compared.
        if version(&found.version).is_none() {
            return Ok(Checked::CurrentVersion(String::new()));
        }
        match latest_offer(c, &found.version, &found.package, true)? {
            Some(offer) => Ok(Checked::Offer(offer)),
            None => Ok(Checked::CurrentVersion(found.version.clone())),
        }
    }
}

impl Package {
    /// The installer to offer on a computer that does not have the app yet.
    pub fn first_install() -> Self {
        if cfg!(windows) {
            Package::Setup
        } else if cfg!(target_os = "macos") {
            Package::Dmg
        } else {
            Package::Deb
        }
    }
}

/// The installer offer for the app's latest release and this kind of installation, with its
/// SHA256SUMS digest. `only_newer` is for an installed copy of version `installed`: it gets
/// `None` when it is not older. A computer without the app passes `false`.
pub(crate) fn latest_offer(
    c: &Context,
    installed: &str,
    package: &Package,
    only_newer: bool,
) -> Result<Option<Offer>, String> {
    let id = "lifeboat";
    let bytes = c.fetch(id, LATEST, |b| release(b).map(|_| ()))?;
    let release = release(&bytes)?;
    let tag = release.tag_name.trim_start_matches('v').to_owned();
    if only_newer && !newer(&tag, installed) {
        return Ok(None);
    }
    let name = package.asset(&tag);
    if !release.assets.iter().any(|a| a.name == name) {
        return Err("This CAD Lifeboat release has no installer for this computer yet.".into());
    }
    let sums_url = format!("{DOWNLOADS}{}/SHA256SUMS", release.tag_name);
    let sums = c.fetch(id, &sums_url, |b| {
        std::str::from_utf8(b)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })?;
    let sha256 = checksum(&sums, &name)
        .ok_or("The CAD Lifeboat checksum list does not name its installer.")?;
    let summary = release
        .body
        .as_deref()
        .and_then(super::notes::first_line)
        .or_else(|| release.name.as_deref().and_then(super::notes::first_line))
        .unwrap_or_default();
    Ok(Some(Offer {
        item: id.into(),
        installed: installed.into(),
        summary,
        action: Action::Install {
            url: format!("{DOWNLOADS}{}/{name}", release.tag_name),
            sha256,
        },
        version: tag,
    }))
}

/// Whether the app is installed on this computer.
pub fn installed() -> bool {
    detect().is_some()
}

/// The version in a macOS `Info.plist` (XML form). A binary plist has none we can read.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn plist_version(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let after = text.split("<key>CFBundleShortVersionString</key>").nth(1)?;
    let start = after.find("<string>")? + "<string>".len();
    let value = after.get(start..)?.split("</string>").next()?.trim();
    version(value).map(|_| value.to_owned())
}

/// The version in an AppImage's file name, `CAD.Lifeboat_<version>_<arch>.AppImage`.
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
pub(crate) fn appimage_version(file: &str) -> Option<String> {
    let rest = file.strip_prefix("CAD.Lifeboat_")?;
    let (value, tail) = rest.split_once('_')?;
    (tail.ends_with(".AppImage") && version(value).is_some()).then(|| value.to_owned())
}

/// The reading of the Windows uninstall entry: `<DisplayVersion>|<WindowsInstaller>`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn windows_entry(text: &str) -> Option<Found> {
    let (shown, msi) = text.trim().split_once('|')?;
    let shown = shown.trim();
    Some(Found {
        version: version(shown).map(|_| shown.to_owned()).unwrap_or_default(),
        package: if msi.trim() == "1" {
            Package::Msi
        } else {
            Package::Setup
        },
    })
}

/// The newest AppImage of the app in `folder`, by the version in its file name.
#[cfg_attr(any(target_os = "windows", target_os = "macos"), allow(dead_code))]
pub(crate) fn newest_appimage(folder: &Path) -> Option<Found> {
    std::fs::read_dir(folder)
        .ok()?
        .take(2000)
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let found = appimage_version(path.file_name()?.to_str()?)?;
            path.is_file().then_some((version(&found)?, found, path))
        })
        .max_by_key(|(key, _, _)| *key)
        .map(|(_, version, path)| Found {
            version,
            package: Package::AppImage(path),
        })
}

#[cfg(target_os = "windows")]
fn detect() -> Option<Found> {
    use std::os::windows::process::CommandExt;

    let script = r#"$k='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'; Get-ItemProperty -Path $k -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -eq 'CAD Lifeboat' } | Select-Object -First 1 | ForEach-Object { "$($_.DisplayVersion)|$($_.WindowsInstaller)" }"#;
    let output = std::process::Command::new("powershell.exe")
        .creation_flags(0x0800_0000)
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| windows_entry(std::str::from_utf8(&output.stdout).ok()?))
        .flatten()
}

#[cfg(target_os = "macos")]
fn detect() -> Option<Found> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    [
        Some(PathBuf::from("/Applications")),
        home.map(|h| h.join("Applications")),
    ]
    .into_iter()
    .flatten()
    .map(|d| d.join("CAD Lifeboat.app/Contents/Info.plist"))
    .find(|p| p.is_file())
    .map(|plist| Found {
        version: std::fs::read(&plist)
            .ok()
            .and_then(|b| plist_version(&b))
            .unwrap_or_default(),
        package: Package::Dmg,
    })
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn detect() -> Option<Found> {
    // The .deb records its version with the package manager.
    let output = std::process::Command::new("dpkg-query")
        .args(["-W", "-f=${Status}|${Version}", "cad-lifeboat"])
        .output()
        .ok()
        .filter(|o| o.status.success());
    if let Some(text) = output.and_then(|o| String::from_utf8(o.stdout).ok()) {
        if let Some((status, shown)) = text.split_once('|') {
            if status.ends_with("installed") && !status.contains("not-installed") {
                let shown = shown.trim().split('-').next().unwrap_or_default();
                return Some(Found {
                    version: version(shown).map(|_| shown.to_owned()).unwrap_or_default(),
                    package: Package::Deb,
                });
            }
        }
    }
    // An AppImage records its version only in its file name, in the folders such apps live in.
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    ["Applications", ".local/bin", "AppImages", "Downloads"]
        .iter()
        .find_map(|folder| newest_appimage(&home.join(folder)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::{
        cache::Cache,
        source::{Response, SystemClock, Transport},
    };
    use std::sync::{Arc, Mutex};

    const HASH: &str = "45f7fc208a2d7cbc84983462056aa5da7fec4692d7f063c49684cee096315e1a";

    /// A fake release feed: nothing here touches the network.
    struct Feed;
    impl Transport for Feed {
        fn get(&self, endpoint: &str, _: Option<&str>) -> Result<Response, String> {
            let bytes = if endpoint == LATEST {
                let names = [
                    "amd64.AppImage",
                    "amd64.deb",
                    "universal.dmg",
                    "x64-setup.exe",
                    "x64_en-US.msi",
                ];
                serde_json::to_vec(&serde_json::json!({
                    "tag_name": "v0.2.0", "name": "CAD Lifeboat 0.2.0",
                    "body": "The second release of CAD Lifeboat. It keeps your exports.\n\n- Detail.",
                    "assets": names.iter().map(|n| serde_json::json!({"name": format!("CAD.Lifeboat_0.2.0_{n}")})).collect::<Vec<_>>(),
                }))
                .unwrap()
            } else {
                assert_eq!(endpoint, format!("{DOWNLOADS}v0.2.0/SHA256SUMS"));
                [
                    "CAD.Lifeboat_0.2.0_amd64.AppImage",
                    "CAD.Lifeboat_0.2.0_amd64.deb",
                    "CAD.Lifeboat_0.2.0_universal.dmg",
                    "CAD.Lifeboat_0.2.0_x64-setup.exe",
                    "CAD.Lifeboat_0.2.0_x64_en-US.msi",
                ]
                .iter()
                .map(|n| format!("{HASH}  {n}\n"))
                .collect::<String>()
                .into_bytes()
            };
            Ok(Response::Body { bytes, etag: None })
        }
    }
    fn context() -> Context {
        Context {
            clock: Arc::new(SystemClock),
            transport: Arc::new(Feed),
            cache: Arc::new(Mutex::new(Cache::default())),
            generation: None,
        }
    }
    fn found(version: &str, package: Package) -> Lifeboat {
        Lifeboat {
            found: Some(Found {
                version: version.into(),
                package,
            }),
        }
    }

    #[test]
    fn newer_release_becomes_a_checked_installer_offer_with_its_notes() {
        for (package, file) in [
            (Package::Msi, "x64_en-US.msi"),
            (Package::Setup, "x64-setup.exe"),
            (Package::Dmg, "universal.dmg"),
            (Package::Deb, "amd64.deb"),
            (Package::AppImage("/x/a.AppImage".into()), "amd64.AppImage"),
        ] {
            let Checked::Offer(offer) = found("0.1.0", package).check(&context()).unwrap() else {
                panic!("missing offer");
            };
            assert_eq!(offer.item, "lifeboat");
            assert_eq!(
                (offer.installed.as_str(), offer.version.as_str()),
                ("0.1.0", "0.2.0")
            );
            assert!(offer
                .summary
                .starts_with("The second release of CAD Lifeboat."));
            assert_eq!(
                offer.action,
                Action::Install {
                    url: format!("{DOWNLOADS}v0.2.0/CAD.Lifeboat_0.2.0_{file}"),
                    sha256: HASH.into()
                }
            );
        }
    }

    #[test]
    fn a_computer_without_the_app_gets_the_latest_installer_checked_against_the_sums() {
        for package in [Package::Setup, Package::Dmg, Package::first_install()] {
            let file = package.asset("0.2.0");
            let offer = latest_offer(&context(), "", &package, false)
                .unwrap()
                .unwrap();
            assert_eq!(offer.version, "0.2.0");
            assert_eq!(
                offer.action,
                Action::Install {
                    url: format!("{DOWNLOADS}v0.2.0/{file}"),
                    sha256: HASH.into()
                }
            );
        }
        // An installed copy that is current gets no offer; a first install always does.
        assert!(latest_offer(&context(), "0.2.0", &Package::Deb, true)
            .unwrap()
            .is_none());
    }

    #[test]
    fn current_missing_and_unreadable_installs_make_no_offer() {
        assert!(matches!(
            found("0.2.0", Package::Deb).check(&context()).unwrap(),
            Checked::CurrentVersion(v) if v == "0.2.0"
        ));
        assert!(matches!(
            found("0.3.0", Package::Deb).check(&context()).unwrap(),
            Checked::CurrentVersion(_)
        ));
        assert!(matches!(
            found("", Package::Dmg).check(&context()).unwrap(),
            Checked::CurrentVersion(v) if v.is_empty()
        ));
        assert!(matches!(
            Lifeboat { found: None }.check(&context()).unwrap(),
            Checked::Current
        ));
    }

    #[test]
    fn unsupported_releases_and_checksums_are_refused() {
        for bad in [
            serde_json::json!({"tag_name":"0.2.0"}),
            serde_json::json!({"tag_name":"v0.2.0","draft":true}),
            serde_json::json!({"tag_name":"v0.2.0","prerelease":true}),
            serde_json::json!({"tag_name":"latest"}),
        ] {
            assert!(release(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
        assert_eq!(
            checksum(format!("{HASH}  a.msi\n").as_bytes(), "a.msi").as_deref(),
            Some(HASH)
        );
        assert_eq!(
            checksum(format!("{HASH} *a.msi\n").as_bytes(), "a.msi").as_deref(),
            Some(HASH)
        );
        assert!(checksum(format!("{HASH}  a.msi\n").as_bytes(), "b.msi").is_none());
        assert!(checksum(b"abc  a.msi\n", "a.msi").is_none());
    }

    #[test]
    fn installed_version_is_read_from_what_each_system_records() {
        let plist = b"<dict><key>CFBundleName</key><string>CAD Lifeboat</string>\n<key>CFBundleShortVersionString</key>\n<string>0.1.0</string></dict>";
        assert_eq!(plist_version(plist).as_deref(), Some("0.1.0"));
        assert!(plist_version(b"bplist00").is_none());
        assert_eq!(
            appimage_version("CAD.Lifeboat_0.1.0_amd64.AppImage").as_deref(),
            Some("0.1.0")
        );
        assert!(appimage_version("Other_0.1.0_amd64.AppImage").is_none());
        assert!(appimage_version("CAD.Lifeboat_0.1.0_amd64.deb").is_none());
        assert_eq!(
            windows_entry("0.1.0|1\r\n"),
            Some(Found {
                version: "0.1.0".into(),
                package: Package::Msi
            })
        );
        assert_eq!(
            windows_entry("0.1.0|"),
            Some(Found {
                version: "0.1.0".into(),
                package: Package::Setup
            })
        );
        assert_eq!(windows_entry("|").unwrap().version, "");
        assert!(windows_entry("").is_none());
        let folder = tempfile::tempdir().unwrap();
        for name in [
            "CAD.Lifeboat_0.1.0_amd64.AppImage",
            "CAD.Lifeboat_0.10.1_amd64.AppImage",
            "notes.txt",
        ] {
            std::fs::write(folder.path().join(name), b"x").unwrap();
        }
        let newest = newest_appimage(folder.path()).unwrap();
        assert_eq!(newest.version, "0.10.1");
        assert!(
            matches!(newest.package, Package::AppImage(p) if p.ends_with("CAD.Lifeboat_0.10.1_amd64.AppImage"))
        );
        assert!(newest_appimage(&folder.path().join("missing")).is_none());
    }
}
