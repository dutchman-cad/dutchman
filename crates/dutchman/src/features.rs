//! Internal rollout settings. Keep experimental features out of visible settings and help.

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
}
