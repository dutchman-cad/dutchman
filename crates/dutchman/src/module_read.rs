//! Reading a file with a community module the person names (`convert --with`).
//!
//! Dutchman never starts a community module because a file has its extension. When a file's type
//! is unknown and an installed module is known to read it, [`unknown_type_hint`] says which
//! module and the command that uses it. It starts nothing.
//!
//! In a folder run ([`InFolder`]), the named module reads only the files whose type Dutchman does
//! not read itself.

use std::collections::BTreeSet;
use std::path::Path;

use dutchman_core::{module_host, Format};

use crate::module_list;

/// The module a person named for a folder of files, and the file types it says it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InFolder {
    /// What `--with` is for each file: the path of the program that was asked, so every file is
    /// read by the same one.
    pub with: String,
    pub name: String,
    /// The extensions it reads, lowercase, without the dot.
    pub reads: Vec<String>,
}

impl InFolder {
    /// Finds the module and asks it what it reads. Refuses one with no type of its own, because
    /// it would read nothing in a folder.
    pub fn ask(with: &str) -> Result<Self, String> {
        let program = module_host::find(with)?;
        let name = module_host::program_name(&program)?;
        let info = module_host::info(&program, &name)?;
        if info.reads.is_empty() {
            return Err(format!("the {name} module does not read files"));
        }
        let program = std::path::absolute(&program).unwrap_or(program);
        let module = Self {
            with: program.to_str().unwrap_or(with).to_owned(),
            name,
            reads: info.reads,
        };
        if module.own_types().is_empty() {
            let list: Vec<String> = module.reads.iter().map(|ext| format!(".{ext}")).collect();
            return Err(format!(
                "the {} module reads only {}, which Dutchman reads itself. In a folder, a module reads only the types Dutchman does not. To read one of these files with the module, name the file.",
                module.name,
                list.join(" and ")
            ));
        }
        Ok(module)
    }

    /// Whether the module reads `path` in a folder run: it lists the type, and Dutchman does not
    /// read that type itself.
    pub fn takes(&self, path: &Path) -> bool {
        dutchman_core::module::name_suffix(path, self.reads.iter().map(String::as_str)).is_some()
            && !reads_itself(path)
    }

    /// The types it reads in a folder run, with the dot.
    pub fn own_types(&self) -> Vec<String> {
        self.reads
            .iter()
            .filter(|ext| !reads_itself(Path::new(&format!("a.{ext}"))))
            .map(|ext| format!(".{ext}"))
            .collect()
    }
}

/// Whether Dutchman has a reader of its own for `path`.
fn reads_itself(path: &Path) -> bool {
    Format::from_path(path).is_some() || crate::tool_library::is_library(path)
}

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

/// `text` as one word for a shell: bare when it is plain, else quoted. On Windows, double quotes
/// (a file name cannot hold one); elsewhere, single quotes, inside which nothing is special.
fn quoted(text: &str, windows: bool) -> String {
    let plain = |c: char| {
        c.is_alphanumeric() && c.is_ascii()
            || matches!(c, '_' | '-' | '.' | '/' | '+' | '=' | ',' | '@')
            || (windows && matches!(c, '\\' | ':'))
    };
    if !text.is_empty() && !text.starts_with('-') && text.chars().all(plain) {
        text.to_owned()
    } else if windows {
        format!("\"{}\"", text.replace('"', ""))
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

/// Whether `text` can stand in a command to paste. A name can hold control characters. PowerShell
/// also runs `$(...)` within double quotes and takes curly quotes for straight ones, and the
/// Windows command prompt fills in `%NAME%` there.
fn pasteable(text: &str, windows: bool) -> bool {
    let special = |c: char| matches!(c, '$' | '`' | '%' | '\u{201c}' | '\u{201d}' | '\u{201e}');
    !text
        .chars()
        .any(|c| c.is_control() || (windows && special(c)))
}

/// The command that reads `input` with the module `name`, for the shell of `windows` or not. A
/// file name that isn't safe to paste is left for the person to fill in.
fn command_on(input: &Path, name: &str, windows: bool) -> String {
    let mut shown = input.display().to_string();
    if !pasteable(&shown, windows) {
        return format!(
            "dutchman convert FILE --with {name} (with the name of your file in place of FILE)"
        );
    }
    // A name that starts with a dash would be read as an option.
    if shown.starts_with('-') {
        shown.insert_str(0, if windows { ".\\" } else { "./" });
    }
    format!("dutchman convert {} --with {name}", quoted(&shown, windows))
}

/// The command that reads `input` with the module `name`, as it can be pasted into a shell.
pub fn command_for(input: &Path, name: &str) -> String {
    command_on(input, name, cfg!(windows))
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
    fn in_a_folder_a_module_reads_only_what_dutchman_does_not() {
        let module = InFolder {
            with: "boxes".to_owned(),
            name: "boxes".to_owned(),
            reads: vec!["boxes".to_owned(), "step".to_owned()],
        };
        assert!(module.takes(Path::new("sub/a.boxes")));
        assert!(module.takes(Path::new("A.BOXES")));
        assert!(!module.takes(Path::new("a.step")));
        assert!(!module.takes(Path::new("a.txt")));
        assert!(!module.takes(Path::new("boxes")));
        assert_eq!(module.own_types(), [".boxes"]);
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
            hint.contains("dutchman convert 'My Parts.BOXES' --with boxes")
                || hint.contains("dutchman convert \"My Parts.BOXES\" --with boxes"),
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

    #[test]
    fn the_command_survives_a_shell() {
        let unix = |file: &str| command_on(Path::new(file), "boxes", false);
        let windows = |file: &str| command_on(Path::new(file), "boxes", true);
        assert_eq!(unix("a.boxes"), "dutchman convert a.boxes --with boxes");
        assert_eq!(
            unix("it's $HOME `x`; rm.boxes"),
            "dutchman convert 'it'\\''s $HOME `x`; rm.boxes' --with boxes"
        );
        assert_eq!(
            unix("a&b.boxes"),
            "dutchman convert 'a&b.boxes' --with boxes"
        );
        assert_eq!(unix("-x.boxes"), "dutchman convert ./-x.boxes --with boxes");
        assert_eq!(
            windows(r"C:\My Parts\a.boxes"),
            "dutchman convert \"C:\\My Parts\\a.boxes\" --with boxes"
        );
        assert_eq!(
            windows(r"C:\parts\a.boxes"),
            r"dutchman convert C:\parts\a.boxes --with boxes"
        );
        assert_eq!(
            windows("a&b.boxes"),
            "dutchman convert \"a&b.boxes\" --with boxes"
        );
    }

    #[test]
    fn a_name_that_a_shell_would_act_on_is_not_printed_in_the_command() {
        let left_out =
            "dutchman convert FILE --with boxes (with the name of your file in place of FILE)";
        for file in [
            "$(calc).boxes",
            "a`nb.boxes",
            "%PATH%.boxes",
            "a\u{201d}; calc; \u{201c}.boxes",
            "a\nb.boxes",
        ] {
            assert_eq!(command_on(Path::new(file), "boxes", true), left_out);
        }
        for file in ["a\nb.boxes", "a\u{1b}[2J.boxes"] {
            assert_eq!(command_on(Path::new(file), "boxes", false), left_out);
        }
    }
}
