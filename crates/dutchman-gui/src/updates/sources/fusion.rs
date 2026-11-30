use crate::fusion_export::install::{latest_compatible, Release};
use crate::updates::{
    model::{newer, Action, Offer},
    source::{Checked, Context, Source},
};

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
    fn selected(&self, release: Release, known_bad: &[String]) -> Checked {
        // The shared selector falls back to the built-in exporter; policy can exclude it too.
        if known_bad.contains(&release.version) || !newer(&release.version, &self.installed) {
            return Checked::Current;
        }
        Checked::Offer(Offer {
            item: "fusion".into(),
            installed: self.installed.clone(),
            version: release.version,
            summary: if release.built_in {
                "Use the built-in compatible Fusion exporter."
            } else {
                "A newer compatible Fusion exporter is available."
            }
            .into(),
            action: Action::Install {
                url: release.zip_url,
                sha256: release.sha256,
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
        let release = latest_compatible(
            &|url| {
                c.fetch(self.id(), url, |bytes| {
                // Selection and install metadata validation belong to the shared selector.
                serde_json::from_slice::<serde_json::Value>(bytes)
                    .map(|_| ())
                    .map_err(|_| "Fusion exporter release information could not be read. Try again later.".into())
            })
            },
            &known_bad,
        );
        Ok(self.selected(release, &known_bad))
    }
}

/// Recheck after concurrent policy refresh, before publishing the one snapshot.
pub(crate) fn apply_policy(offer: Offer, policy: &[u8], c: &Context) -> Option<Offer> {
    let known_bad = super::policy::fusion_exporter_known_bad(policy);
    if !known_bad.contains(&offer.version) {
        return Some(offer);
    }
    let source = Fusion {
        installed: offer.installed,
        os: String::new(),
        known_bad: Vec::new(),
    };
    // Reuse the candidates fetched during the pass, without HTTP on the snapshot/UI thread.
    let release = latest_compatible(
        &|url| {
            c.cache
                .lock()
                .map_err(|_| "Update cache is busy. Try again.".to_owned())?
                .get("fusion", url)
                .map(|entry| entry.body.clone())
                .ok_or_else(|| "Fusion exporter release information is not cached yet.".into())
        },
        &known_bad,
    );
    match source.selected(release, &known_bad) {
        Checked::Offer(offer) => Some(offer),
        _ => None,
    }
}

#[cfg(test)]
mod safety_tests {
    use super::*;
    use crate::updates::{
        cache::Cache,
        source::{Clock, Response, Transport},
    };
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };
    const FEED: &str = "https://api.github.com/repos/cad-lifeboat/fusion-bulk-export/releases";
    struct Time;
    impl Clock for Time {
        fn now(&self) -> u64 {
            100
        }
    }
    struct Feeds(BTreeMap<String, Vec<u8>>);
    impl Transport for Feeds {
        fn get(&self, url: &str, _: Option<&str>) -> Result<Response, String> {
            self.0
                .get(url)
                .cloned()
                .map(|bytes| Response::Body {
                    bytes,
                    etag: Some("synthetic".into()),
                })
                .ok_or_else(|| "offline".into())
        }
    }
    fn context(versions: &[&str]) -> Context {
        let mut bodies = BTreeMap::new();
        let mut releases = Vec::new();
        for version in versions {
            let base = format!(
                "https://github.com/cad-lifeboat/fusion-bulk-export/releases/download/v{version}"
            );
            let url = format!("{base}/FusionBulkExport-release.json");
            bodies.insert(
                url.clone(),
                serde_json::to_vec(&serde_json::json!({
                    "version":version,"protocol":1,"sha256":"b".repeat(64),
                    "zip_url":format!("{base}/export.zip")
                }))
                .unwrap(),
            );
            releases.push(
                serde_json::json!({"draft":false,"prerelease":false,"assets":[{
                    "name":"FusionBulkExport-release.json","browser_download_url":url
                }]}),
            );
        }
        bodies.insert(FEED.into(), serde_json::to_vec(&releases).unwrap());
        Context {
            generation: None,
            clock: Arc::new(Time),
            transport: Arc::new(Feeds(bodies)),
            cache: Arc::new(Mutex::new(Cache::default())),
        }
    }
    fn source(policy: &[u8]) -> Fusion {
        Fusion::from_policy("0.4.1".into(), "windows".into(), policy)
    }
    fn offered(result: Checked) -> Offer {
        let Checked::Offer(offer) = result else {
            panic!("expected an exporter offer")
        };
        offer
    }
    #[test]
    fn policy_known_bad_release_falls_back_to_builtin() {
        let c = context(&["0.4.4"]);
        let source = source(br#"{"fusion_exporter_known_bad":["0.4.4"]}"#);
        // The built-in exporter is now newer than 0.4.1, so fallback is an offer.
        let offer = offered(source.check(&c).unwrap());
        let pin = crate::fusion_export::install::PIN;
        assert_eq!(offer.version, pin.version);
        assert!(
            matches!(offer.action, Action::Install { url, sha256 } if url == pin.zip_url && sha256 == pin.sha256)
        );
        c.cache.lock().unwrap().put(
            "policy",
            dutchman::report_policy::REFRESH_URL,
            include_bytes!("../../../../dutchman/assets/report-policy.json").to_vec(),
            None,
            101,
        );
        assert_eq!(offered(source.check(&c).unwrap()).version, "0.4.4");
    }
    #[test]
    fn policy_skips_newest_and_selects_older_compatible_release() {
        let c = context(&["0.4.4", "0.4.2"]);
        let source = source(br#"{"fusion_exporter_known_bad":["0.4.4"]}"#);
        let offer = offered(source.check(&c).unwrap());
        assert_eq!(offer.version, "0.4.2");
        assert!(
            matches!(offer.action, Action::Install { url, .. } if url.ends_with("/v0.4.2/export.zip"))
        );
    }
    #[test]
    fn fallback_never_offers_an_excluded_builtin_or_a_downgrade() {
        let c = context(&[]);
        let source = Fusion {
            installed: "0.4.1".into(),
            os: "windows".into(),
            known_bad: vec![crate::fusion_export::install::PIN.version.into()],
        };
        assert!(matches!(source.check(&c).unwrap(), Checked::Current));
        let source = Fusion {
            installed: "99.0.0".into(),
            known_bad: vec![],
            ..source
        };
        assert!(matches!(
            source.check(&context(&["0.4.4"])).unwrap(),
            Checked::Current
        ));
        assert!(matches!(source.check(&c).unwrap(), Checked::Current));
    }
    #[test]
    fn concurrent_policy_selects_an_older_cached_release_without_network() {
        struct NoNetwork;
        impl Transport for NoNetwork {
            fn get(&self, _: &str, _: Option<&str>) -> Result<Response, String> {
                panic!("snapshot reduction must not fetch")
            }
        }
        let mut c = context(&["0.4.5", "0.4.4"]);
        let offer = offered(source(b"{}").check(&c).unwrap());
        assert_eq!(offer.version, "0.4.5");
        c.transport = Arc::new(NoNetwork);
        let policy = br#"{"fusion_exporter_known_bad":["0.4.5"]}"#;
        assert_eq!(apply_policy(offer, policy, &c).unwrap().version, "0.4.4");
    }
    #[test]
    fn conditional_cache_reuses_the_shared_feed_and_manifests() {
        struct Unchanged;
        impl Transport for Unchanged {
            fn get(&self, _: &str, etag: Option<&str>) -> Result<Response, String> {
                assert_eq!(etag, Some("synthetic"));
                Ok(Response::Unchanged)
            }
        }
        let mut c = context(&["0.4.4"]);
        let source = source(b"{}");
        assert_eq!(offered(source.check(&c).unwrap()).version, "0.4.4");
        c.transport = Arc::new(Unchanged);
        assert_eq!(offered(source.check(&c).unwrap()).version, "0.4.4");
    }
}
