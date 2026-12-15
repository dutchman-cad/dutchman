// Shared only by test modules; no production dependency or output changes.
use std::path::Path;

pub fn check(path: &Path, actual: &str) -> Result<(), String> {
    check_normalized(path, actual, str::to_owned)
}

pub fn check_normalized(
    path: &Path,
    actual: &str,
    normalize: impl Fn(&str) -> String,
) -> Result<(), String> {
    if std::env::var_os("DUTCHMAN_UPDATE_GOLDEN").is_some_and(|value| value == "1") {
        return std::fs::write(path, actual)
            .map_err(|error| format!("Could not write {}: {error}", path.display()));
    }
    let expected = std::fs::read_to_string(path).map_err(|error| {
        format!(
            "Could not read {}: {error}. Run this test with DUTCHMAN_UPDATE_GOLDEN=1 to create it.",
            path.display()
        )
    })?;
    compare(path, &lf(&normalize(&expected)), &lf(&normalize(actual)))
}

/// `text` with every `\r\n` line ending replaced by `\n`, so a golden checked out with
/// Windows line endings matches the same output.
pub fn lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn compare(path: &Path, expected: &str, actual: &str) -> Result<(), String> {
    if expected == actual {
        return Ok(());
    }
    let mut diff = format!(
        "Golden differs: {}\n--- expected\n+++ actual\n",
        path.display()
    );
    let mut old = expected.split_inclusive('\n');
    let mut new = actual.split_inclusive('\n');
    let mut line = 1;
    loop {
        match (old.next(), new.next()) {
            (None, None) => break,
            (a, b) if a == b => {}
            (a, b) => {
                diff.push_str(&format!("@@ line {line} @@\n"));
                for (prefix, text) in [("-", a), ("+", b)] {
                    if let Some(text) = text {
                        diff.push_str(prefix);
                        diff.push_str(text);
                        if !text.ends_with('\n') {
                            diff.push_str("\n\\ No newline at end of file\n");
                        }
                    }
                }
            }
        }
        line += 1;
    }
    Err(diff)
}

#[test]
fn golden_diff_shows_changed_lines_and_final_newlines() {
    let path = Path::new("example.golden");
    assert!(compare(path, "same\n", "same\n").is_ok());
    let diff = compare(path, "same\nold\n", "same\nnew").unwrap_err();
    assert!(diff.contains("@@ line 2 @@\n-old\n+new\n"));
    assert!(diff.contains("No newline at end of file"));
    assert!(compare(path, "", "added\n").unwrap_err().contains("+added"));
    assert!(compare(path, "removed\n", "")
        .unwrap_err()
        .contains("-removed"));
}

#[test]
fn a_crlf_golden_matches_the_lf_output_and_keeps_escapes() {
    let path = Path::new("example.golden");
    let golden = "{\r\n  \"a\": 1\r\n}\r\n";
    assert!(compare(path, &lf(golden), &lf("{\n  \"a\": 1\n}\n")).is_ok());
    assert_eq!(lf("a\rb\\n"), "a\rb\\n");
}
