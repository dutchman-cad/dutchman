//! Experimental combined update engine. No UI or legacy scheduler changes.
pub mod cache;
pub mod model;
pub mod scheduler;
pub mod source;
pub mod sources {
    pub mod app;
    pub mod electronics;
    pub mod fusion;
    pub mod policy;
    pub mod solidcraft;
}
/// The sole feature reader. Construction is lazy, including when disabled.
pub fn enabled() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(value) = TEST_ENABLED.with(|v| v.get()) {
        return value;
    }
    std::env::var("DUTCHMAN_COMBINED_UPDATES").as_deref() == Ok("1")
}
pub fn start(make: impl FnOnce() -> scheduler::Scheduler) -> Option<scheduler::Scheduler> {
    enabled().then(make)
}
#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "test-support"))]
thread_local! { static TEST_ENABLED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) }; }
#[cfg(any(test, feature = "test-support"))]
pub fn with_test_enabled<R>(enabled: bool, run: impl FnOnce() -> R) -> R {
    struct Reset(Option<bool>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_ENABLED.with(|v| v.set(self.0));
        }
    }
    let _reset = Reset(TEST_ENABLED.with(|v| v.replace(Some(enabled))));
    run()
}
