use crate::updates::{
    model::{newer, version, Action, Offer},
    source::{Checked, Context, Source},
};
use serde::Deserialize;
const FEED:&str = "https://github.com/cad-lifeboat/fusion-bulk-export/releases/latest/download/FusionBulkExport-release.json";
#[derive(Deserialize)]
struct Release {
    version: String,
    zip_url: String,
    sha256: String,
    protocol: u64,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}
fn compatible(bytes: &[u8]) -> Result<Release, String> {
    let r: Release = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let url = url::Url::parse(&r.zip_url).map_err(|e| e.to_string())?;
    if r.version.starts_with('v')
        || version(&r.version).is_none()
        || r.protocol != 1
        || r.draft
        || r.prerelease
        || r.sha256.len() != 64
        || !r.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || url.scheme() != "https"
        || url.host_str() != Some("github.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url
            .path()
            .starts_with("/cad-lifeboat/fusion-bulk-export/releases/download/")
        || !url.path().ends_with(".zip")
    {
        return Err(
            "This Fusion exporter release is not supported yet. Use the built-in version.".into(),
        );
    }
    Ok(r)
}
pub struct Fusion {
    pub installed: String,
    /// From Dutchman's validated daily policy copy, never from Lifeboat.
    pub known_bad: Vec<String>,
    pub os: String,
}
impl Fusion {
    pub fn from_policy(installed: String, os: String, policy: &[u8]) -> Self {
        Self {
            installed,
            os,
            known_bad: super::policy::fusion_exporter_known_bad(policy),
        }
    }
    fn fallback(&self, known_bad: &[String]) -> Checked {
        let pin = crate::fusion_export::install::PIN;
        if known_bad.iter().any(|v| v == pin.version) || !newer(pin.version, &self.installed) {
            return Checked::Current;
        }
        Checked::Offer(Offer {
            item: "fusion".into(),
            installed: self.installed.clone(),
            version: pin.version.into(),
            summary: "Use the built-in compatible Fusion exporter.".into(),
            action: Action::Install {
                url: pin.zip_url.into(),
                sha256: pin.sha256.into(),
            },
        })
    }
}
impl Source for Fusion {
    fn id(&self) -> &'static str {
        "fusion"
    }
    fn applicable(&self) -> bool {
        matches!(self.os.as_str(), "windows" | "macos")
    }
    fn check(&self, c: &Context) -> Result<Checked, String> {
        let known_bad = c
            .cache
            .lock()
            .map_err(|_| "Update cache is busy. Try again.")?
            .get("policy", dutchman::report_policy::REFRESH_URL)
            .filter(|entry| super::policy::validate(&entry.body).is_ok())
            .map(|entry| super::policy::fusion_exporter_known_bad(&entry.body))
            .unwrap_or_else(|| self.known_bad.clone());
        // Preserve the built-in installer as fallback; no unchecked manifest can become an install action.
        let bytes = match c.fetch(self.id(), FEED, |b| compatible(b).map(|_| ())) {
            Ok(b) => b,
            Err(_) => return Ok(self.fallback(&known_bad)),
        };
        let release = compatible(&bytes)?;
        if known_bad.contains(&release.version) {
            return Ok(self.fallback(&known_bad));
        }
        if !newer(&release.version, &self.installed) {
            return Ok(Checked::Current);
        }
        let summary = super::notes::inline(&bytes, &["notes", "body", "title", "name"])
            .or_else(|| {
                let url = url::Url::parse(&release.zip_url).ok()?;
                let tag = url.path_segments()?.nth(4)?;
                super::notes::release(c, self.id(), "cad-lifeboat/fusion-bulk-export", tag)
            })
            .unwrap_or_default();
        Ok(Checked::Offer(Offer {
            item: self.id().into(),
            installed: self.installed.clone(),
            version: release.version,
            summary,
            action: Action::Install {
                url: release.zip_url,
                sha256: release.sha256,
            },
        }))
    }
}

/// Recheck after concurrent policy refresh, before publishing the one snapshot.
pub(crate) fn apply_policy(offer: Offer, policy: &[u8]) -> Option<Offer> {
    let known_bad = super::policy::fusion_exporter_known_bad(policy);
    if !known_bad.contains(&offer.version) {
        return Some(offer);
    }
    let source = Fusion {
        installed: offer.installed,
        os: String::new(),
        known_bad: Vec::new(),
    };
    match source.fallback(&known_bad) {
        Checked::Offer(offer) => Some(offer),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_release_metadata_before_install() {
        let good = serde_json::json!({"version":"0.5.0","protocol":1,"zip_url":"https://github.com/cad-lifeboat/fusion-bulk-export/releases/download/v0.5.0/export.zip","sha256":"a".repeat(64)});
        assert!(compatible(&serde_json::to_vec(&good).unwrap()).is_ok());
        for (key, value) in [
            ("version", serde_json::json!("1.2")),
            ("sha256", serde_json::json!("bad")),
            ("protocol", serde_json::json!(2)),
            ("draft", serde_json::json!(true)),
            ("prerelease", serde_json::json!(true)),
            (
                "zip_url",
                serde_json::json!("https://example.com/export.zip"),
            ),
        ] {
            let mut bad = good.clone();
            bad[key] = value;
            assert!(
                compatible(&serde_json::to_vec(&bad).unwrap()).is_err(),
                "{key}"
            );
        }
    }
}

#[cfg(test)]
mod safety_tests {
    use super::*;
    use crate::updates::{
        cache::Cache,
        source::{Clock, Response, Transport},
    };
    use std::sync::{Arc, Mutex};
    struct Time;
    impl Clock for Time {
        fn now(&self) -> u64 {
            100
        }
    }
    struct Feed;
    impl Transport for Feed {
        fn get(&self, _: &str, _: Option<&str>) -> Result<Response, String> {
            Ok(Response::Body { bytes:serde_json::to_vec(&serde_json::json!({"version":"0.4.4","protocol":1,"zip_url":"https://github.com/cad-lifeboat/fusion-bulk-export/releases/download/v0.4.4/export.zip","sha256":"b".repeat(64)})).unwrap(),etag:None })
        }
    }
    #[test]
    fn policy_known_bad_release_falls_back_to_builtin() {
        let c = Context {
            generation: None,
            clock: Arc::new(Time),
            transport: Arc::new(Feed),
            cache: Arc::new(Mutex::new(Cache::default())),
        };
        let source = Fusion::from_policy(
            "0.4.1".into(),
            "windows".into(),
            br#"{"fusion_exporter_known_bad":["0.4.4"]}"#,
        );
        assert!(matches!(source.check(&c).unwrap(), Checked::Current));
        c.cache.lock().unwrap().put(
            "policy",
            dutchman::report_policy::REFRESH_URL,
            include_bytes!("../../../../dutchman/assets/report-policy.json").to_vec(),
            None,
            101,
        );
        assert!(matches!(source.check(&c).unwrap(), Checked::Offer(_)));
    }
}
