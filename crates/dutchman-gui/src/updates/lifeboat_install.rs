//! Updating the CAD Lifeboat app from its release: download the platform installer, check it
//! against the release's SHA256SUMS (the digest on the offer), then run or open it. The download
//! and check are Dutchman's own update code (`update::package`).
use super::{model::Offer, sources::lifeboat};
use crate::i18n::Text;
use std::path::Path;
use std::process::Command;

/// The largest installer accepted; the real ones are under 100 MB.
const MAX_INSTALLER: u64 = 512 * 1024 * 1024;

/// Installs the app on a computer that does not have it: its latest release's installer for
/// this kind of computer, checked against the release's SHA256SUMS, then run or opened.
pub(crate) fn install_latest() -> Result<(), String> {
    use super::source::{Context, Http, SystemClock};
    use std::sync::{Arc, Mutex};
    let context = Context {
        clock: Arc::new(SystemClock),
        generation: None,
        transport: Arc::new(Http),
        cache: Arc::new(Mutex::new(super::cache::Cache::default())),
    };
    let offer = lifeboat::latest_offer(&context, "", &lifeboat::Package::first_install(), false)?
        .ok_or_else(|| super::say(Text::UpdatesLifeboatReleaseUnsupported, &[]))?;
    install(&offer)
}

pub(crate) fn install(offer: &Offer) -> Result<(), String> {
    install_with(offer, &crate::update::package::download)
}

type Fetch<'a> = dyn Fn(&str, u64, &mut dyn std::io::Write) -> Result<(), String> + 'a;

fn install_with(offer: &Offer, fetch: &Fetch) -> Result<(), String> {
    let super::model::Action::Install { url, sha256 } = &offer.action else {
        return Ok(());
    };
    let name = url
        .strip_prefix(lifeboat::DOWNLOADS)
        .and_then(|rest| rest.split_once('/'))
        .map(|(_, name)| name)
        .filter(|name| {
            name.starts_with("CAD.Lifeboat_") && !name.contains(['/', '\\']) && !name.contains("..")
        })
        .ok_or_else(|| super::say(Text::UpdatesLifeboatDownloadUnsupported, &[]))?;
    let logs = dutchman::diagnostics::default_folder()?;
    std::fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
    let folder = tempfile::Builder::new()
        .prefix("lifeboat-update-")
        .tempdir_in(&logs)
        .map_err(|e| e.to_string())?;
    let path = folder.path().join(name);
    let mut file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    fetch(url, MAX_INSTALLER, &mut file)?;
    drop(file);
    crate::update::package::verify(&path, sha256)?;
    let hand_over = |program: &str| -> Result<(), String> {
        // visible: Open the app, file, folder or installer requested by the user.
        let mut command = dutchman_launcher::visible_command(program);
        command.arg(&path);
        dutchman_core::activity::start(&command, "open the CAD Lifeboat installer");
        command.spawn().map(|_| ()).map_err(|e| {
            super::say(
                Text::UpdatesLifeboatOpenFailed,
                &[("reason", &e.to_string())],
            )
        })
    };
    if name.ends_with(".msi") {
        // visible: Open the app, file, folder or installer requested by the user.
        run(dutchman_launcher::visible_command("msiexec")
            .arg("/i")
            .arg(&path)
            .args(["/passive", "/norestart"]))
    } else if name.ends_with("-setup.exe") {
        // visible: Open the app, file, folder or installer requested by the user.
        run(dutchman_launcher::visible_command(&path).arg("/S"))
    } else if name.ends_with(".dmg") {
        // The disk image opens in Finder; its installer is dragging the app to Applications.
        hand_over("open")?;
        keep(folder)
    } else if name.ends_with(".deb") {
        // The system's software installer asks for the password itself.
        hand_over("xdg-open")?;
        keep(folder)
    } else if name.ends_with(".AppImage") {
        replace_appimage(&path, name)
    } else {
        Err(super::say(Text::UpdatesLifeboatDownloadUnsupported, &[]))
    }
}

/// The installer or disk image must outlive this process; the folder is left for the user.
fn keep(folder: tempfile::TempDir) -> Result<(), String> {
    let _ = folder.keep();
    Ok(())
}

fn run(command: &mut Command) -> Result<(), String> {
    dutchman_core::activity::start(command, "install CAD Lifeboat");
    let status = command.status().map_err(|e| {
        super::say(
            Text::UpdatesLifeboatStartFailed,
            &[("reason", &e.to_string())],
        )
    })?;
    // 3010: installed, a restart is pending.
    if status.success() || status.code() == Some(3010) {
        Ok(())
    } else {
        Err(super::say(Text::UpdatesLifeboatUnfinished, &[]))
    }
}

/// Puts the new AppImage beside the old one (the file name carries the version) and removes
/// the old one only after the new one is in place and executable.
fn replace_appimage(downloaded: &Path, name: &str) -> Result<(), String> {
    let Some(lifeboat::Found {
        package: lifeboat::Package::AppImage(old),
        ..
    }) = lifeboat::Lifeboat::detect().found
    else {
        return Err(super::say(Text::UpdatesLifeboatAppImageMissing, &[]));
    };
    let target = old
        .parent()
        .ok_or_else(|| super::say(Text::UpdatesLifeboatAppImageNoFolder, &[]))?
        .join(name);
    let staged = target.with_extension("AppImage.part");
    std::fs::copy(downloaded, &staged).map_err(|e| {
        super::say(
            Text::UpdatesLifeboatWriteFailed,
            &[("reason", &e.to_string())],
        )
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    std::fs::rename(&staged, &target).map_err(|e| e.to_string())?;
    if old != target {
        let _ = std::fs::remove_file(&old);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::model::Action;
    use sha2::{Digest, Sha256};

    fn offer(url: &str, sha256: &str) -> Offer {
        Offer {
            item: "lifeboat".into(),
            installed: "0.1.0".into(),
            version: "0.2.0".into(),
            summary: String::new(),
            action: Action::Install {
                url: url.into(),
                sha256: sha256.into(),
            },
        }
    }

    #[test]
    fn a_download_that_does_not_match_its_checksum_is_refused_and_never_run() {
        let url = format!("{}v0.2.0/CAD.Lifeboat_0.2.0_amd64.deb", lifeboat::DOWNLOADS);
        let fake: &Fetch = &|_, _, out| {
            out.write_all(b"not the installer")
                .map_err(|e| e.to_string())
        };
        let error = install_with(&offer(&url, &"0".repeat(64)), fake).unwrap_err();
        assert!(error.contains("checksum"), "{error}");
    }

    #[test]
    fn only_the_apps_own_release_files_are_downloaded() {
        let fake: &Fetch = &|_, _, _| panic!("no download for a refused address");
        for url in [
            "https://example.com/CAD.Lifeboat_0.2.0_amd64.deb",
            &format!("{}v0.2.0/other.deb", lifeboat::DOWNLOADS),
            &format!("{}v0.2.0/CAD.Lifeboat_../x.deb", lifeboat::DOWNLOADS),
        ] {
            assert!(
                install_with(&offer(url, &"0".repeat(64)), fake).is_err(),
                "{url}"
            );
        }
    }

    #[test]
    fn checksum_of_the_downloaded_bytes_is_what_the_offer_names() {
        let digest: String = Sha256::digest(b"abc")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x");
        std::fs::write(&file, b"abc").unwrap();
        assert!(crate::update::package::verify(&file, &digest).is_ok());
    }
}
