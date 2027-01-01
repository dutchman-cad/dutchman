//! Check the command scopes recorded beside option-bearing skill paragraphs.
use super::Cli;
use clap::CommandFactory;
use std::collections::BTreeSet;
use std::path::Path;

fn options(text: &str) -> BTreeSet<&str> {
    text.split("--")
        .skip(1)
        .map(|tail| {
            tail.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                .next()
                .unwrap_or_default()
                .trim_end_matches('-')
        })
        .filter(|name| name.starts_with(|c: char| c.is_ascii_alphabetic()))
        .collect()
}

fn check_skill(text: &str) -> Result<usize, String> {
    let mut root = Cli::command();
    // Materialize inherited global arguments and generated help/version options.
    root.build();
    let mut checked = 0;
    for (index, paragraph) in text.split("\n\n").enumerate() {
        let paragraph = paragraph.trim();
        let mentioned = options(paragraph);
        if mentioned.is_empty() {
            continue;
        }
        let (scope, body) = paragraph
            .strip_prefix("<!-- cli-options: ")
            .and_then(|p| p.split_once(" -->\n"))
            .ok_or_else(|| format!("paragraph {} needs a cli-options scope", index + 1))?;
        if matches!(
            scope,
            "external:solidcraft-cli" | "external:electronics-module"
        ) {
            continue;
        }
        let mentioned = options(body);
        let mut covered = BTreeSet::new();
        for group in scope.split("; ") {
            let (paths, selected) = match group.split_once(": ") {
                Some((paths, names)) => (paths, names.split(',').collect::<BTreeSet<_>>()),
                None => (group, mentioned.clone()),
            };
            for path in paths.split(" | ") {
                let mut command = &root;
                if path != "root" {
                    for name in path.split_whitespace() {
                        command = command.find_subcommand(name).ok_or_else(|| {
                            format!("paragraph {}: unknown command {path}", index + 1)
                        })?;
                    }
                }
                for option in &selected {
                    let exists = command.get_arguments().any(|arg| {
                        arg.get_long() == Some(*option)
                            || arg.get_all_aliases().is_some_and(|a| a.contains(option))
                    });
                    if !exists {
                        return Err(format!(
                            "paragraph {}: --{option} is not an option of {path}",
                            index + 1
                        ));
                    }
                    checked += 1;
                }
            }
            covered.extend(selected);
        }
        if covered != mentioned {
            return Err(format!(
                "paragraph {}: scope options differ from the text",
                index + 1
            ));
        }
    }
    Ok(checked)
}

#[test]
fn skill_options_exist_on_their_commands() {
    let skills = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills");
    let mut checked = 0;
    for entry in std::fs::read_dir(skills).unwrap() {
        let path = entry.unwrap().path().join("SKILL.md");
        if path.is_file() {
            let text = std::fs::read_to_string(&path).unwrap();
            checked +=
                check_skill(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        }
    }
    assert!(checked > 0, "no skill options were checked");
}

#[test]
fn skill_option_checker_rejects_removed_and_misplaced_options() {
    assert!(check_skill("<!-- cli-options: convert -->\nUse `--removed-option`.").is_err());
    assert!(check_skill("<!-- cli-options: inspect -->\nUse `--out-dir DIR`.").is_err());
    assert!(check_skill("Use `--json`.").is_err());
    assert!(check_skill("<!-- cli-options: onshape fetch -->\nUse `--max-calls 50`.").is_ok());
    assert!(
        check_skill("<!-- cli-options: convert -->\nUse `--no-stand-up` and `--quiet`.").is_ok()
    );
}

#[test]
fn skill_option_checker_handles_whitespace_and_mixed_scopes() {
    assert!(check_skill("\n<!-- cli-options: convert -->\nUse `--quiet`.\n").is_ok());
    assert!(check_skill(
        "<!-- cli-options: convert: json; convert-all: out-dir -->\nUse `--json` and `--out-dir`."
    )
    .is_ok());
    assert!(
        check_skill("<!-- cli-options: convert: json -->\nUse `--json` and `--quiet`.").is_err()
    );
}
