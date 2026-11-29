//! Internal rollout settings. Keep experimental features out of visible settings and help.

/// Features available to internal acceptance tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Enable Sync link records and, in later slices, Sync entry points.
    pub sync: bool,
}

impl Settings {
    /// The single reader for rollout configuration, shared by every entry point.
    /// Only an explicit "1" enables Sync; missing or unknown values stay off.
    pub fn load() -> Self {
        Self::from_override(std::env::var("DUTCHMAN_FEATURE_SYNC").ok().as_deref())
    }

    fn from_override(value: Option<&str>) -> Self {
        Self {
            sync: value == Some("1"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_requires_explicit_opt_in() {
        assert!(!Settings::default().sync);
        for value in [None, Some(""), Some("0"), Some("true"), Some("unknown")] {
            assert!(!Settings::from_override(value).sync);
        }
        assert!(Settings::from_override(Some("1")).sync);
    }
}
