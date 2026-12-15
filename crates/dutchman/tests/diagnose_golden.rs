//! The text report of `dutchman diagnose` on the synthetic cube, with timings, memory and the
//! build line normalized.
// Tests run their programs directly.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::unwrap_used)]

use std::process::Command;

const GOLDEN: &str = include_str!("diagnose_golden/synthetic_cube.report.txt");

fn is_number(token: &str) -> bool {
    !token.is_empty() && token.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Collapses column padding and replaces every duration and memory figure with a placeholder.
fn normalize(text: &str) -> String {
    let mut lines = text.lines();
    let mut out = String::from("<build line>\n");
    lines.next();
    for line in lines {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let mut words: Vec<String> = Vec::new();
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            let unit = tokens.get(at + 1).copied();
            match unit {
                Some("ms" | "s") if is_number(token) => {
                    words.push("<time>".into());
                    at += 2;
                }
                Some("min") if is_number(token) => {
                    words.push("<time>".into());
                    at += 2;
                    if tokens.get(at + 1) == Some(&"s") {
                        at += 2;
                    }
                }
                Some("MB" | "GB") if is_number(token) => {
                    words.push("<memory>".into());
                    at += 2;
                }
                _ => {
                    words.push((*token).to_owned());
                    at += 1;
                }
            }
        }
        out.push_str(&words.join(" "));
        out.push('\n');
    }
    out
}

#[test]
fn diagnose_text_report_on_the_synthetic_cube_matches_the_golden() {
    let dir = tempfile::tempdir().unwrap();
    let input = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../dutchman-core/tests/fixtures/synthetic_cube.ipt"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .env("DUTCHMAN_NO_TRASH", "1")
        .env("DUTCHMAN_SOLIDCRAFT_SEARCH", "none")
        .args(["diagnose", input, "--out"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::fs::read_to_string(dir.path().join("diagnose/report.txt")).unwrap();
    let actual = normalize(&text);
    assert_eq!(actual, GOLDEN, "actual report:\n{actual}");
}

#[test]
fn normalizing_replaces_figures_and_padding() {
    let text = "header\n1     1     ok             write    -            12 ms       3 MB       5\nReading the design: 1.5 s, 1.2 GB\nx 2 min 5 s\n";
    assert_eq!(
        normalize(text),
        "<build line>\n1 1 ok write - <time> <memory> 5\nReading the design: <time>, <memory>\nx <time>\n"
    );
}
