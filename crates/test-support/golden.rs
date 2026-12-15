//! Shared by the golden-file tests of several crates (included with `#[path]`, tests only).
//!
//! A golden file is compared as text after both sides use `\n` line endings, and a path
//! is compared with `/` separators, so a test passes the same on Windows and Linux.

/// `text` with every `\r\n` line ending replaced by `\n`.
pub fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// `path` with every `\` separator replaced by `/`. For path values only: do not use it
/// on a whole golden text, where `\` can be an escape.
pub fn slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// Asserts `actual` equals `golden`, ignoring CRLF against LF.
#[track_caller]
pub fn assert_golden(actual: &str, golden: &str, what: &str) {
    assert_eq!(lf(actual), lf(golden), "{what}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crlf_golden_matches_the_lf_output() {
        let golden = "{\r\n  \"a\": 1\r\n}\r\n";
        assert_golden("{\n  \"a\": 1\n}\n", golden, "crlf");
        assert_golden(golden, "{\n  \"a\": 1\n}\n", "crlf actual");
    }

    #[test]
    fn a_lone_carriage_return_and_escapes_are_kept() {
        assert_eq!(lf("a\rb\\n"), "a\rb\\n");
    }

    #[test]
    fn a_backslash_path_matches_its_slash_form() {
        assert_eq!(slashes("tests\\golden\\a.json"), "tests/golden/a.json");
        assert_eq!(slashes("tests/golden/a.json"), "tests/golden/a.json");
    }
}
