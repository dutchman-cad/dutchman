//! The words of `dutchman module list`, `install`, and `remove`: arguments, the notice before an
//! install, the question, and the report. The logic is in the parent module and prints nothing.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

use dutchman_core::module_package;
use serde_json::{json, Value};

use super::{
    cache_file, downloads_off, found_in, install, load, overview, prepare, remove, Entry,
    Installed, Listing, Live, Overview, Plan, Prepared, Seen, World, NO_DOWNLOADS,
};

/// Show the community modules and which of them are installed.
#[derive(clap::Args)]
pub struct ListArgs {
    /// Print one JSON document (`dutchman.modules/1`) instead of text.
    #[arg(long)]
    #[arg(verbatim_doc_comment)]
    json: bool,
}

/// Download a community module, check it, and install it for you.
///
/// A module is a full program made by someone else. Read what this prints before you agree.
#[derive(clap::Args)]
#[command(verbatim_doc_comment)]
pub struct InstallArgs {
    /// The module's name, as `dutchman module list` shows it.
    #[arg(verbatim_doc_comment)]
    name: String,
    /// Install without asking. The notice about the module is still printed.
    #[arg(long)]
    #[arg(verbatim_doc_comment)]
    yes: bool,
    /// Replace a program of the same name that we did not install.
    #[arg(long)]
    #[arg(verbatim_doc_comment)]
    force: bool,
}

/// Remove a module that `dutchman module install` installed.
#[derive(clap::Args)]
pub struct RemoveArgs {
    /// The module's name.
    #[arg(verbatim_doc_comment)]
    name: String,
    /// Remove a program we did not install, or one that changed since we installed it.
    #[arg(long)]
    #[arg(verbatim_doc_comment)]
    force: bool,
}

fn modules_folder() -> Result<std::path::PathBuf, String> {
    dutchman_launcher::modules_folder()
        .ok_or_else(|| "We could not find your modules folder.".to_owned())
}

/// `dutchman module list`.
pub fn run_list(args: &ListArgs) -> Result<String, String> {
    // Nothing is started to answer this: only what we recorded at install time is read.
    let found = dutchman_launcher::modules_folder()
        .map(|folder| found_in(&folder))
        .unwrap_or_default();
    report(
        &Live,
        cache_file().as_deref(),
        !downloads_off(),
        &found,
        module_package::platform(),
        args.json,
    )
    // The caller adds the last line break.
    .map(|text| text.trim_end().to_owned())
}

/// `dutchman module install`.
pub fn run_install(args: &InstallArgs) -> Result<String, String> {
    if downloads_off() {
        return Err(format!(
            "Downloads are turned off ({NO_DOWNLOADS}), so we cannot install a module."
        ));
    }
    let folder = modules_folder()?;
    let listing = load(&Live, cache_file().as_deref(), true)?;
    if listing.saved_age.is_some() {
        return Err(format!(
            "{} We need the current list to install a module.",
            listing.problem.unwrap_or_default()
        ));
    }
    let plan = match prepare(
        &listing.list,
        &args.name,
        &folder,
        module_package::platform(),
        args.force,
    )? {
        Prepared::Current { installed, listed } => {
            return Ok(already(&args.name, &installed, &listed))
        }
        Prepared::Ready(plan) => plan,
    };
    // The notice is always printed, with or without --yes.
    println!("{}", notice(&plan));
    let terminal = std::io::stdin().is_terminal();
    if !agreed(args.yes, terminal, &mut ask)? {
        return Ok("Nothing was installed.".into());
    }
    let done = install(&Live, &plan, &folder)?;
    Ok(finished(&plan, &done))
}

/// `dutchman module remove`.
pub fn run_remove(args: &RemoveArgs) -> Result<String, String> {
    let folder = modules_folder()?;
    let gone = remove(&args.name, &folder, args.force)?;
    Ok(format!("Removed {} ({}).", gone.name, gone.path.display()))
}

fn ask() -> Option<String> {
    print!("Install this module? [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).ok()?;
    Some(line)
}

/// Whether the person agreed: `--yes`, or an answer at a terminal. Without either, an error
/// that says what to do. The default answer is no.
pub(super) fn agreed(
    yes: bool,
    terminal: bool,
    answer: &mut dyn FnMut() -> Option<String>,
) -> Result<bool, String> {
    if yes {
        return Ok(true);
    }
    if !terminal {
        return Err(
            "There is no terminal to ask you on. Run the command again with --yes to install."
                .into(),
        );
    }
    Ok(answer().is_some_and(|line| {
        let line = line.trim();
        line.eq_ignore_ascii_case("y") || line.eq_ignore_ascii_case("yes")
    }))
}

fn already(name: &str, installed: &str, listed: &str) -> String {
    format!(
        "{name} {installed} is already installed, and the list has {listed}. Nothing was changed."
    )
}

fn finished(plan: &Plan, done: &Installed) -> String {
    let mut text = match &plan.replaces {
        Some(old) => format!("Updated {} from {old} to {}.", done.name, done.version),
        None => format!("Installed {} {}.", done.name, done.version),
    };
    if !done.recorded {
        text.push_str(" We could not save our record of it, so removing it later needs --force.");
    }
    text
}

fn standing_words(entry: &Entry) -> &'static str {
    match entry.standing {
        super::Standing::Official => "official (made by the Dutchman project)",
        super::Standing::Community => "community (made by someone else)",
        super::Standing::Unverified => "unverified (listed, and we say nothing more about it)",
    }
}

fn extensions(list: &[String]) -> String {
    if list.is_empty() {
        "nothing".into()
    } else {
        list.iter()
            .map(|extension| format!(".{extension}"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// What the person sees before agreeing to an install.
pub(super) fn notice(plan: &Plan) -> String {
    let entry = &plan.entry;
    let mut text = format!(
        "{} ({}) {}\n  Made by:    {}\n  Repository: {}\n  License:    {}\n  Standing:   {}\n  Reads:      {}\n  Writes:     {}\n  Download:   {} bytes\n",
        entry.display_name,
        entry.name,
        entry.version,
        entry.author,
        entry.repository,
        entry.license,
        standing_words(entry),
        extensions(&entry.reads),
        extensions(&entry.writes),
        plan.asset.size,
    );
    if plan.replaces_other {
        text.push_str("\nThis replaces a program of the same name that we did not install.\n");
    }
    text.push_str(match entry.standing {
        super::Standing::Official => {
            "\nBefore you install:\n  This is a full program. It can do anything you can do on this computer.\n"
        }
        super::Standing::Community | super::Standing::Unverified => {
            "\nBefore you install:\n  This is a full program made by someone else. It can do anything you can do on this computer. We do not maintain it, and we have not done a security review of it.\n"
        }
    });
    text
}

pub(super) fn age_words(seconds: u64) -> String {
    let (count, unit) = if seconds < 60 {
        return "less than a minute".into();
    } else if seconds < 3600 {
        (seconds / 60, "minute")
    } else if seconds < 86_400 {
        (seconds / 3600, "hour")
    } else {
        (seconds / 86_400, "day")
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// The whole of `dutchman module list`: the list, what is installed, and a warning for each
/// installed module the list withdrew. Gets the list through `world`.
pub(super) fn report(
    world: &dyn World,
    cache: Option<&Path>,
    online: bool,
    found: &[Seen],
    platform: Option<&str>,
    as_json: bool,
) -> Result<String, String> {
    let listing = load(world, cache, online)?;
    let view = overview(&listing.list, found, platform);
    if as_json {
        let mut text = serde_json::to_string_pretty(&json_report(&listing, &view))
            .map_err(|error| error.to_string())?;
        text.push('\n');
        return Ok(text);
    }
    Ok(text_report(&listing, &view))
}

fn json_report(listing: &Listing, view: &Overview) -> Value {
    let modules: Vec<Value> = view
        .rows
        .iter()
        .map(|row| {
            let entry = &row.entry;
            json!({
                "name": entry.name,
                "display_name": entry.display_name,
                "description": entry.description,
                "author": entry.author,
                "repository": entry.repository,
                "license": entry.license,
                "standing": entry.standing.word(),
                "reads": entry.reads,
                "writes": entry.writes,
                "interface": entry.interface,
                "version": entry.version.to_string(),
                "installed": row.installed,
                "installed_version": row.installed_version.as_ref().map(ToString::to_string),
                "update_available": row.update,
                "available_here": row.here,
                "withdrawn": entry.withdrawn.as_ref().map(|reason| json!({"reason": reason})),
            })
        })
        .collect();
    let unlisted: Vec<Value> = view
        .unlisted
        .iter()
        .map(|one| {
            json!({
                "name": one.name,
                "version": one.version.as_ref().map(ToString::to_string),
                "path": one.path.display().to_string(),
                "problem": one.problem,
            })
        })
        .collect();
    let warnings: Vec<Value> = view
        .warnings
        .iter()
        .map(|warning| json!({"name": warning.name, "reason": warning.reason}))
        .collect();
    json!({
        "schema": "dutchman.modules/1",
        "source": {
            "saved_copy": listing.saved_age.is_some(),
            "age_seconds": listing.saved_age,
            "problem": listing.problem,
        },
        "modules": modules,
        "installed_not_listed": unlisted,
        "withdrawn_installed": warnings,
        "notes": listing.list.notes,
    })
}

fn status(row: &super::Row) -> String {
    let entry = &row.entry;
    let mut parts = Vec::new();
    match (&row.installed_version, row.installed) {
        (Some(version), _) => parts.push(format!("installed ({version})")),
        (None, true) => parts.push("installed, version not known".to_owned()),
        (None, false) => parts.push("not installed".to_owned()),
    }
    if let Some(reason) = &entry.withdrawn {
        parts.push(format!("withdrawn: {reason}"));
    } else if entry.interface != dutchman_core::module::INTERFACE {
        parts.push("needs a different version of Dutchman".to_owned());
    } else if !row.here {
        parts.push("no download for this computer yet".to_owned());
    } else if row.update {
        parts.push(format!("update to {} is available", entry.version));
    }
    parts.join("; ")
}

fn text_report(listing: &Listing, view: &Overview) -> String {
    let mut text = String::new();
    if let Some(age) = listing.saved_age {
        text.push_str(&format!(
            "{} Showing the list saved {} ago.\n\n",
            listing.problem.clone().unwrap_or_default(),
            age_words(age)
        ));
    }
    text.push_str(
        "Community modules are programs made by other people. Dutchman does not maintain them.\n\n",
    );
    if view.rows.is_empty() {
        text.push_str("The list has no modules.\n");
    }
    for row in &view.rows {
        let entry = &row.entry;
        text.push_str(&format!(
            "{}  {}  {}  by {}\n  {}\n  Reads: {}. Writes: {}.\n  {}\n\n",
            entry.name,
            entry.version,
            entry.standing.word(),
            entry.author,
            entry.description,
            extensions(&entry.reads),
            extensions(&entry.writes),
            status(row),
        ));
    }
    if !view.unlisted.is_empty() {
        text.push_str("Installed, and not on the list:\n");
        for one in &view.unlisted {
            let how = match (&one.version, &one.problem) {
                (Some(version), _) => version.to_string(),
                (None, Some(why)) => format!("({why})"),
                (None, None) => "(version not known)".to_owned(),
            };
            let note = if one.name == "electronics" {
                " (it updates itself in Settings)"
            } else {
                ""
            };
            text.push_str(&format!("  {} {how}{note}\n", one.name));
        }
        text.push('\n');
    }
    for warning in &view.warnings {
        text.push_str(&format!(
            "Warning: {} was withdrawn from the list. Reason given: {}\n  Remove it with `dutchman module remove {}`.\n",
            warning.name, warning.reason, warning.name
        ));
    }
    for note in &listing.list.notes {
        text.push_str(&format!("Left out of the list: {note}\n"));
    }
    if !view.rows.is_empty() {
        text.push_str("Install one with `dutchman module install NAME`.\n");
    }
    text
}
