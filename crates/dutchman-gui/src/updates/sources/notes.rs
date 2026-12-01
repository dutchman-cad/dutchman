//! Optional release notes share the bounded, conditional feed cache.
use crate::updates::source::Context;
use serde::Deserialize;
#[derive(Default, Deserialize)]
struct Notes {
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    name: Option<String>,
}
/// The whole note, trimmed. Windows show its summary and keep the rest for hover.
pub(super) fn first_line(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(4000).collect())
}
/// Display-only fields never affect release eligibility or verified asset metadata.
pub(super) fn inline(bytes: &[u8], keys: &[&str]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    keys.iter().find_map(|key| {
        value
            .get(*key)
            .and_then(serde_json::Value::as_str)
            .and_then(first_line)
    })
}

pub(super) fn release(
    context: &Context,
    source: &str,
    repository: &str,
    tag: &str,
) -> Option<String> {
    let mut url = url::Url::parse(&format!(
        "https://api.github.com/repos/{repository}/releases/tags/"
    ))
    .ok()?;
    url.path_segments_mut().ok()?.pop_if_empty().push(tag);
    let bytes = context
        .fetch(source, url.as_str(), |bytes| {
            serde_json::from_slice::<Notes>(bytes)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .ok()?;
    let notes: Notes = serde_json::from_slice(&bytes).ok()?;
    first_line(notes.body.as_deref().unwrap_or_default())
        .or_else(|| first_line(notes.name.as_deref().unwrap_or_default()))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::{
        cache::Cache,
        source::{Response, SystemClock, Transport},
    };
    use std::sync::{Arc, Mutex};
    struct Feed(&'static [u8]);
    impl Transport for Feed {
        fn get(&self, _: &str, _: Option<&str>) -> Result<Response, String> {
            Ok(Response::Body {
                bytes: self.0.to_vec(),
                etag: None,
            })
        }
    }
    #[test]
    fn release_notes_keep_the_whole_text_then_title_and_allow_missing_notes() {
        for (bytes, expected) in [
            (
                br#"{"body":"\nKeep board placements.\nFull notes.","name":"Release title"}"#
                    .as_slice(),
                Some("Keep board placements.\nFull notes."),
            ),
            (
                br#"{"body":" ","name":"Resume interrupted exports."}"#.as_slice(),
                Some("Resume interrupted exports."),
            ),
            (
                br#"{"body":null,"name":"Resume interrupted exports."}"#.as_slice(),
                Some("Resume interrupted exports."),
            ),
            (br#"{}"#.as_slice(), None),
        ] {
            let context = Context {
                clock: Arc::new(SystemClock),
                transport: Arc::new(Feed(bytes)),
                cache: Arc::new(Mutex::new(Cache::default())),
                generation: None,
            };
            assert_eq!(
                release(&context, "electronics", "example/module", "v0.1.4").as_deref(),
                expected
            );
        }
    }
    struct ReleaseFeed;
    impl Transport for ReleaseFeed {
        fn get(&self, endpoint: &str, _: Option<&str>) -> Result<Response, String> {
            let value = if endpoint.starts_with("https://api.github.com/") {
                assert!(endpoint.ends_with("/tags/v0.1.4"), "{endpoint}");
                serde_json::json!({"body":"Keep board and component names.\nFull release notes.","name":"Release title"})
            } else if endpoint.contains("dutchman-electronics") {
                let target = crate::module_update::platform().unwrap();
                let extension = if target.contains("windows") {
                    "zip"
                } else {
                    "tar.gz"
                };
                serde_json::json!({"name":"dutchman-electronics","version":"0.1.4","notes":null,"body":13,"interface":dutchman_core::module::INTERFACE,
                    "assets":{target:{"file":format!("dutchman-electronics-0.1.4-{target}.{extension}"),"sha256":"a".repeat(64)}}})
            } else {
                serde_json::json!({"version":"0.1.4","protocol":1,"notes":null,"body":13,"zip_url":"https://github.com/cad-lifeboat/fusion-bulk-export/releases/download/v0.1.4/export.zip","sha256":"b".repeat(64)})
            };
            Ok(Response::Body {
                bytes: serde_json::to_vec(&value).unwrap(),
                etag: None,
            })
        }
    }
    #[test]
    fn module_and_exporter_offers_show_their_release_notes() {
        use crate::updates::{
            source::{Checked, Source},
            sources::{electronics::Electronics, fusion::Fusion},
        };
        let context = Context {
            clock: Arc::new(SystemClock),
            transport: Arc::new(ReleaseFeed),
            cache: Arc::new(Mutex::new(Cache::default())),
            generation: None,
        };
        let mut sources: Vec<Box<dyn Source>> = vec![Box::new(Fusion {
            installed: "0.1.3".into(),
            known_bad: vec![],
            os: "windows".into(),
        })];
        if crate::module_update::platform().is_some() {
            sources.push(Box::new(Electronics {
                installed: "0.1.3".into(),
            }));
        }
        for source in sources {
            let Checked::Offer(offer) = source.check(&context).unwrap() else {
                panic!("missing offer");
            };
            assert_eq!(
                offer.summary,
                "Keep board and component names.\nFull release notes."
            );
        }
    }
}
