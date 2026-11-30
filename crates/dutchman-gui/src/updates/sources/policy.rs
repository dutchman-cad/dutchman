use crate::updates::source::{Checked, Context, Source};
pub struct Policy;
impl Source for Policy {
    fn id(&self) -> &'static str {
        "policy"
    }
    fn cadence(&self) -> u64 {
        86400
    }
    fn check(&self, c: &Context) -> Result<Checked, String> {
        c.fetch(self.id(), dutchman::report_policy::REFRESH_URL, validate)
            .map(Checked::Silent)
    }
}

pub(crate) fn validate(bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    dutchman::report_policy::ReportPolicy::parse(text).map(|_| ())
}

/// Optional Dutchman-owned safety data. A malformed field is ignored as a whole.
pub fn fusion_exporter_known_bad(bytes: &[u8]) -> Vec<String> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Vec::new();
    };
    let Some(list) = value
        .get("fusion_exporter_known_bad")
        .and_then(|v| v.as_array())
        .filter(|v| v.len() <= 1024)
    else {
        return Vec::new();
    };
    list.iter()
        .map(|v| {
            v.as_str()
                .filter(|s| !s.starts_with('v') && super::super::model::version(s).is_some())
                .map(str::to_owned)
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_exporter_safety_data_is_lenient() {
        assert_eq!(
            fusion_exporter_known_bad(br#"{"fusion_exporter_known_bad":["0.4.4"]}"#),
            vec!["0.4.4"]
        );
        for bytes in [
            br#"{}"#.as_slice(),
            br#"{"fusion_exporter_known_bad":false}"#,
            br#"{"fusion_exporter_known_bad":["0.4.4",7]}"#,
            br#"{"fusion_exporter_known_bad":["oops"]}"#,
        ] {
            assert!(fusion_exporter_known_bad(bytes).is_empty());
        }
    }
}
