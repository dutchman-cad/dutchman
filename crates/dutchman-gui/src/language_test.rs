//! Runs a test with `DUTCHMAN_LANGUAGE` set, to check that a window starts in that language.

/// True inside the child process, where the language is German; the caller then asserts. In
/// the parent it runs the module's `starts_in_german` test in its own process, so the variable
/// cannot reach other tests, and returns false.
#[allow(clippy::unwrap_used)]
pub(crate) fn in_german(module: &str) -> bool {
    const CHILD: &str = "DUTCHMAN_LANGUAGE_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    // The test harness names tests without the crate.
    let module = module.split_once("::").map_or(module, |(_, module)| module);
    let output = dutchman_core::background_command(std::env::current_exe().unwrap())
        .args(["--exact", &format!("{module}::starts_in_german")])
        .env(CHILD, "1")
        .env("DUTCHMAN_LANGUAGE", "de-DE")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && text.contains("1 passed"),
        "{module}: {text}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}
