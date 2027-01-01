//! Check names, rather than parsing examples: external subcommands accept file shorthand.

#![allow(clippy::indexing_slicing)]

use clap::CommandFactory;

fn unknown_commands(text: &str) -> Vec<String> {
    let root = super::Cli::command();
    let mut errors = Vec::new();
    for (line_number, line) in text.lines().enumerate() {
        for (offset, _) in line.match_indices("dutchman ") {
            // Ignore package names, URLs, and other programs ending in "dutchman".
            if line[..offset]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '-' | '_'))
            {
                continue;
            }
            let example = line[offset + "dutchman ".len()..]
                .split('`')
                .next()
                .unwrap_or_default();
            let mut command = &root;
            for word in example.split_whitespace() {
                let name = word.trim_end_matches(['.', ',', ';', ')']);
                if name.starts_with('-')
                    || name == "<command>"
                    || (command.get_name() == "dutchman"
                        && std::path::Path::new(name).extension().is_some())
                    || !command.has_subcommands()
                {
                    break;
                }
                match command.find_subcommand(name) {
                    Some(child) => command = child,
                    None => {
                        errors.push(format!(
                            "line {}: {} has no command {name:?}",
                            line_number + 1,
                            command.get_name()
                        ));
                        break;
                    }
                }
            }
        }
    }
    errors
}

#[test]
fn guide_commands_exist() {
    let errors = unknown_commands(include_str!("../../../../docs/guide.md"));
    assert!(
        errors.is_empty(),
        "Fix docs/guide.md:\n{}",
        errors.join("\n")
    );
}

#[test]
fn guide_command_checker_catches_removed_and_nested_commands() {
    let errors = unknown_commands(
        "Use `dutchman removed` or `dutchman onshape removed`.\n\
         ```sh\ndutchman removed-code-block input.f3d\n```",
    );
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert!(errors[0].contains("removed"));
    assert!(errors[1].contains("onshape"));
    assert!(errors[2].contains("line 3"));
}

#[test]
fn guide_command_checker_accepts_prose_blocks_and_multiple_mentions() {
    assert!(unknown_commands(
        "Use `dutchman library.tools` or `dutchman <command> --help`.\n\
         Use `dutchman convert part.f3d` or `dutchman onshape fetch URL`.\n\
         ```sh\ndutchman report --folder reports\n```\n\
         Run `dutchman onshape login`, then `dutchman onshape logout`.\n\
         `dutchman` commands, dutchman.json, other-dutchman removed, /bin/dutchman ignored",
    )
    .is_empty());
}
