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
        #[cfg(any(test, feature = "test-support"))]
        if let Some(settings) = TEST_SETTINGS.get() {
            return settings;
        }
        Self::from_override(std::env::var("DUTCHMAN_FEATURE_SYNC").ok().as_deref())
    }

    fn from_override(value: Option<&str>) -> Self {
        Self {
            sync: value == Some("1"),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_SETTINGS: std::cell::Cell<Option<Settings>> = const { std::cell::Cell::new(None) };
}

/// Run a test with thread-local rollout settings, restoring them even on unwind.
/// Spawned threads must establish their own scope.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn with_test_settings<T>(settings: Settings, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Settings>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_SETTINGS.set(self.0);
        }
    }
    let _restore = Restore(TEST_SETTINGS.replace(Some(settings)));
    run()
}

/// Whether `--to solidworks` writes a macro. Only an explicit "1" in
/// `DUTCHMAN_FEATURE_SOLIDWORKS_MACRO` enables it while the writer grows.
pub fn solidworks_macro() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(enabled) = TEST_SOLIDWORKS_MACRO.get() {
        return enabled;
    }
    solidworks_macro_from(
        std::env::var("DUTCHMAN_FEATURE_SOLIDWORKS_MACRO")
            .ok()
            .as_deref(),
    )
}

fn solidworks_macro_from(value: Option<&str>) -> bool {
    value == Some("1")
}

#[cfg(any(test, feature = "test-support"))]
thread_local! {
    static TEST_SOLIDWORKS_MACRO: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Run a test with the SolidWorks macro setting on or off for this thread, restoring it even
/// on unwind.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn with_solidworks_macro<T>(enabled: bool, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_SOLIDWORKS_MACRO.set(self.0);
        }
    }
    let _restore = Restore(TEST_SOLIDWORKS_MACRO.replace(Some(enabled)));
    run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solidworks_macro_requires_explicit_opt_in_and_overrides_are_scoped() {
        for value in [None, Some(""), Some("0"), Some("true"), Some("yes")] {
            assert!(!solidworks_macro_from(value));
        }
        assert!(solidworks_macro_from(Some("1")));
        let before = solidworks_macro();
        with_solidworks_macro(true, || {
            assert!(solidworks_macro());
            with_solidworks_macro(false, || assert!(!solidworks_macro()));
            assert!(solidworks_macro());
            std::thread::spawn(|| assert_eq!(TEST_SOLIDWORKS_MACRO.get(), None))
                .join()
                .unwrap();
        });
        assert_eq!(TEST_SOLIDWORKS_MACRO.get(), None);
        assert_eq!(solidworks_macro(), before);
    }

    #[test]
    fn override_is_scoped_and_thread_local() {
        assert_eq!(TEST_SETTINGS.get(), None);
        let before = Settings::load();
        with_test_settings(Settings { sync: false }, || {
            assert!(!Settings::load().sync);
            with_test_settings(Settings { sync: true }, || {
                assert!(Settings::load().sync);
                std::thread::spawn(|| assert_eq!(TEST_SETTINGS.get(), None))
                    .join()
                    .unwrap();
            });
            assert!(!Settings::load().sync);
        });
        assert_eq!(TEST_SETTINGS.get(), None);
        assert_eq!(Settings::load(), before);
        let _ = std::panic::catch_unwind(|| {
            with_test_settings(Settings { sync: true }, || panic!("test unwind"));
        });
        assert_eq!(TEST_SETTINGS.get(), None);
        assert_eq!(Settings::load(), before);
    }

    #[test]
    fn sync_requires_explicit_opt_in() {
        assert!(!Settings::default().sync);
        for value in [None, Some(""), Some("0"), Some("true"), Some("unknown")] {
            assert!(!Settings::from_override(value).sync);
        }
        assert!(Settings::from_override(Some("1")).sync);
    }
}
