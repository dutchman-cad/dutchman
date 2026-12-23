//! Reading a file with a community module the person names (`convert --with`).
//!
//! Dutchman never starts a community module because a file has its extension. When a file's type
//! is unknown and an installed module is known to read it, [`unknown_type_hint`] says which
//! module and the command that uses it. It starts nothing.

use std::collections::BTreeSet;
use std::path::Path;

use crate::module_list;

/// The file types the installed module `name` reads, as we recorded them when we installed it.
/// `None` when the record does not say: a hint is only given for a module whose record names its
/// types, because asking the module would start it.
pub fn installed_reads(folder: &Path, name: &str) -> Option<Vec<String>> {
    module_list::read_records(folder)
        .into_iter()
        .find(|record| record.name == name)?
        .reads
}

/// The installed modules (ours, unchanged since we installed them) that read `input`'s type.
pub fn modules_reading(
    folder: &Path,
    input: &Path,
    ours: &BTreeSet<String>,
    reads: &dyn Fn(&Path, &str) -> Option<Vec<String>>,
) -> Vec<String> {
    ours.iter()
        .filter(|name| {
            reads(folder, name).is_some_and(|types| {
                dutchman_core::module::name_suffix(input, types.iter().map(String::as_str))
                    .is_some()
            })
        })
        .cloned()
        .collect()
}

/// The command that reads `input` with the module `name`.
pub fn command_for(input: &Path, name: &str) -> String {
    let shown = input.display().to_string();
    let shown = if shown.contains(char::is_whitespace) || shown.contains(['"', '\'']) {
        format!("\"{}\"", shown.replace('"', "\\\""))
    } else {
        shown
    };
    format!("dutchman convert {shown} --with {name}")
}

/// What to tell the person about modules that read `input`'s type: one sentence for each, with
/// the exact command. Empty when none is known to.
pub fn hint_for(input: &Path, names: &[String]) -> Option<String> {
    let (first, rest) = names.split_first()?;
    if rest.is_empty() {
        return Some(format!(
            "The installed module `{first}` reads this type of file. Dutchman never starts a module on its own; to read this file with it, run: {}",
            command_for(input, first)
        ));
    }
    let commands: Vec<String> = names.iter().map(|name| command_for(input, name)).collect();
    Some(format!(
        "These installed modules read this type of file: {}. Dutchman never starts a module on its own; to read this file with one, run one of: {}",
        names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", "),
        commands.join("; ")
    ))
}

/// The hint for an input of an unknown type, from the modules installed in the per-user folder.
pub fn unknown_type_hint(input: &Path) -> Option<String> {
    let folder = dutchman_launcher::modules_folder()?;
    let ours = module_list::ours(&folder);
    let names = modules_reading(&folder, input, &ours, &installed_reads);
    hint_for(input, &names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_record_that_does_not_say_what_a_module_reads_gives_no_hint() {
        let folder = Path::new("modules");
        let found = modules_reading(
            folder,
            Path::new("a.boxes"),
            &set(&["boxes"]),
            &installed_reads,
        );
        assert!(found.is_empty());
        assert_eq!(hint_for(Path::new("a.boxes"), &found), None);
    }

    #[test]
    fn only_modules_that_read_the_type_are_named_and_the_command_is_exact() {
        let reads = |_: &Path, name: &str| match name {
            "boxes" => Some(vec!["boxes".to_owned()]),
            "other" => Some(vec!["xyz".to_owned()]),
            _ => None,
        };
        let found = modules_reading(
            Path::new("m"),
            Path::new("My Parts.BOXES"),
            &set(&["boxes", "other", "unknown"]),
            &reads,
        );
        assert_eq!(found, ["boxes"]);
        let hint = hint_for(Path::new("My Parts.BOXES"), &found).unwrap();
        assert!(hint.contains("`boxes`"), "{hint}");
        assert!(
            hint.contains("dutchman convert \"My Parts.BOXES\" --with boxes"),
            "{hint}"
        );
    }

    #[test]
    fn several_modules_each_get_their_command() {
        let reads = |_: &Path, _: &str| Some(vec!["boxes".to_owned()]);
        let found = modules_reading(
            Path::new("m"),
            Path::new("a.boxes"),
            &set(&["one", "two"]),
            &reads,
        );
        let hint = hint_for(Path::new("a.boxes"), &found).unwrap();
        assert!(
            hint.contains("dutchman convert a.boxes --with one"),
            "{hint}"
        );
        assert!(
            hint.contains("dutchman convert a.boxes --with two"),
            "{hint}"
        );
    }
}
