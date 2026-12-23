//! The words of `dutchman module list`, `install`, and `remove`: arguments, the notice before an
//! install, the question, and the report. The logic is in the parent module and prints nothing.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

use dutchman_core::module_package;
use serde_json::{json, Value};

use super::{
    age_parts, cache_file, downloads_off, found_in, install, load, overview, plan_update, prepare,
    remove, AgeUnit, Entry, Installed, List, Listing, Live, Overview, Plan, Prepared, Seen,
    Warning, World, NO_DOWNLOADS,
};
use crate::modules::Failure;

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

/// Update the modules `dutchman module install` installed to the newest version on the list.
///
/// Without names, every installed module with a newer version listed. A program we did not
/// install, or that changed since, is never touched. A module whose repository or author changed
/// since you installed it needs its own yes, which --yes does not give.
#[derive(clap::Args)]
#[command(verbatim_doc_comment)]
pub struct UpdateArgs {
    /// The modules to update, as `dutchman module list` shows them.
    #[arg(verbatim_doc_comment)]
    names: Vec<String>,
    /// Update without asking. The table of what changes is still printed.
    #[arg(long)]
    #[arg(verbatim_doc_comment)]
    yes: bool,
    /// Print one JSON document (`dutchman.module-update/1`) instead of text.
    #[arg(long)]
    #[arg(verbatim_doc_comment)]
    json: bool,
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

/// `dutchman module update`.
pub fn run_update(args: &UpdateArgs) -> Result<String, Failure> {
    let as_json = args.json;
    let fail = |message: String| failure(message, &Updates::default(), as_json);
    if downloads_off() {
        return Err(fail(format!(
            "Downloads are turned off ({NO_DOWNLOADS}), so we cannot update a module. Nothing was changed."
        )));
    }
    let folder = modules_folder().map_err(&fail)?;
    let listing = load(&Live, cache_file().as_deref(), true).map_err(&fail)?;
    if listing.saved_age.is_some() {
        return Err(fail(format!(
            "{} We need the current list to update a module, and a saved one may be old. Nothing was changed.",
            listing.problem.unwrap_or_default()
        )));
    }
    // With --json the output is one document, so everything said on the way goes to stderr.
    let mut show = |text: &str| {
        if as_json {
            eprintln!("{text}");
        } else {
            println!("{text}");
        }
    };
    let mut question = |prompt: &str| {
        if as_json {
            eprint!("{prompt}");
            let _ = std::io::stderr().flush();
        } else {
            print!("{prompt}");
            let _ = std::io::stdout().flush();
        }
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).ok()?;
        Some(line)
    };
    let done = update_all(
        &Live,
        &folder,
        &listing.list,
        module_package::platform(),
        &args.names,
        args.yes,
        std::io::stdin().is_terminal(),
        &mut question,
        &mut show,
    )
    .map_err(&fail)?;
    if done.failed.is_empty() {
        let message = summary(&done);
        return Ok(if as_json {
            update_json(&done, true, &message).to_string()
        } else {
            message
        });
    }
    let names: Vec<&str> = done.failed.iter().map(|one| one.name.as_str()).collect();
    Err(failure(
        format!(
            "{} of {} modules could not be updated: {}.",
            done.failed.len(),
            done.failed.len() + done.updated.len() + done.declined.len(),
            names.join(", ")
        ),
        &done,
        as_json,
    ))
}

/// What an update did, by module.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Updates {
    pub updated: Vec<(Plan, Installed)>,
    /// A module that was not updated and should have been, and why.
    pub failed: Vec<Warning>,
    /// Modules the person said no to.
    pub declined: Vec<String>,
    /// Installed modules the list withdrew. Never updated.
    pub withdrawn: Vec<Warning>,
}

fn failure(message: String, done: &Updates, as_json: bool) -> Failure {
    Failure {
        json: as_json.then(|| update_json(done, false, &message).to_string()),
        message,
    }
}

fn plural(count: usize) -> String {
    format!("{count} module{}", if count == 1 { "" } else { "s" })
}

/// The last line of a run that failed nowhere.
pub(super) fn summary(done: &Updates) -> String {
    let mut text = match (done.updated.len(), done.declined.is_empty()) {
        (0, true) => return "Nothing to update.".to_owned(),
        (0, false) => "Nothing was updated.".to_owned(),
        (count, _) => format!("Updated {}.", plural(count)),
    };
    if !done.updated.is_empty() && !done.declined.is_empty() {
        text.push_str(&format!(
            " Not updated, as you chose: {}.",
            done.declined.join(", ")
        ));
    }
    text
}

pub(super) fn update_json(done: &Updates, ok: bool, message: &str) -> Value {
    let updated: Vec<Value> = done
        .updated
        .iter()
        .map(|(plan, installed)| {
            json!({
                "name": installed.name,
                "from": plan.replaces,
                "to": installed.version,
                "recorded": installed.recorded,
            })
        })
        .collect();
    let failed: Vec<Value> = done
        .failed
        .iter()
        .map(|one| json!({"name": one.name, "reason": one.reason}))
        .collect();
    let withdrawn: Vec<Value> = done
        .withdrawn
        .iter()
        .map(|one| {
            json!({
                "name": one.name,
                "reason": one.reason,
                "remove": format!("dutchman module remove {}", one.name),
            })
        })
        .collect();
    json!({
        "schema": "dutchman.module-update/1",
        "ok": ok,
        "message": message,
        "updated": updated,
        "failed": failed,
        "declined": done.declined,
        "withdrawn": withdrawn,
    })
}

fn pad(text: &str, width: usize) -> String {
    format!("{text:<width$}")
}

/// The table of what an update would change, and a line for each module whose repository or
/// author is not what it was when we installed it.
pub(super) fn update_table(ready: &[Plan]) -> String {
    let mut rows = vec![[
        "Name".to_owned(),
        "Installed".to_owned(),
        "New".to_owned(),
        "Author".to_owned(),
        "Repository".to_owned(),
    ]];
    for plan in ready {
        let entry = &plan.entry;
        let changed = plan.changed.as_ref();
        let was = |old: Option<&String>| old.map_or(String::new(), |old| format!(" (was {old})"));
        rows.push([
            entry.name.clone(),
            plan.replaces.clone().unwrap_or_default(),
            entry.version.to_string(),
            format!(
                "{}{}",
                entry.author,
                was(changed.and_then(|changed| changed.author.as_ref()))
            ),
            format!(
                "{}{}",
                entry.repository,
                was(changed.and_then(|changed| changed.repository.as_ref()))
            ),
        ]);
    }
    let width = |column: usize| {
        rows.iter()
            .map(|row| row.get(column).map_or(0, |cell| cell.chars().count()))
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..5).map(width).collect();
    let mut text = String::new();
    for row in &rows {
        let cells: Vec<String> = row
            .iter()
            .zip(&widths)
            .map(|(cell, width)| pad(cell, *width))
            .collect();
        text.push_str(cells.join("  ").trim_end());
        text.push('\n');
    }
    for plan in ready {
        if let Some(changed) = &plan.changed {
            let name = &plan.entry.name;
            if let Some(old) = &changed.repository {
                text.push_str(&format!(
                    "\nWarning: the repository of {name} changed since you installed it, from {old} to {}.",
                    plan.entry.repository
                ));
            }
            if let Some(old) = &changed.author {
                text.push_str(&format!(
                    "\nWarning: the author of {name} changed since you installed it, from {old} to {}.",
                    plan.entry.author
                ));
            }
        }
    }
    text.push_str(
        "\nEach is a full program made by someone else. It can do anything you can do on this computer.",
    );
    text
}

/// The whole of `dutchman module update`, after the list is in hand: plans, shows the table,
/// asks, and updates one by one. One that fails keeps its old version and does not stop the
/// others. `ask` gets a question and returns the answer line; `show` prints a line.
#[allow(clippy::too_many_arguments)]
pub(super) fn update_all(
    world: &dyn World,
    folder: &Path,
    list: &List,
    platform: Option<&str>,
    names: &[String],
    yes: bool,
    terminal: bool,
    ask: &mut dyn FnMut(&str) -> Option<String>,
    show: &mut dyn FnMut(&str),
) -> Result<Updates, String> {
    let plan = plan_update(list, names, folder, platform);
    let mut done = Updates {
        failed: plan.problems.clone(),
        withdrawn: plan.withdrawn.clone(),
        ..Updates::default()
    };
    for one in &plan.withdrawn {
        show(&format!(
            "Warning: {} was withdrawn from the list, so we will not update it. Reason given: {}\n  Remove it with `dutchman module remove {}`.",
            one.name, one.reason, one.name
        ));
    }
    for one in &plan.problems {
        show(&format!("Not updated: {}", one.reason));
    }
    if plan.ready.is_empty() {
        return Ok(done);
    }
    show(&update_table(&plan.ready));
    let said_yes = |line: Option<String>| {
        line.is_some_and(|line| {
            let line = line.trim();
            line.eq_ignore_ascii_case("y") || line.eq_ignore_ascii_case("yes")
        })
    };
    let plain = plan
        .ready
        .iter()
        .filter(|one| one.changed.is_none())
        .count();
    if plain > 0 && !yes && !terminal {
        return Err(
            "There is no terminal to ask you on. Run the command again with --yes to update."
                .into(),
        );
    }
    // Every question comes first, so the person can walk away once the updates start.
    let mut go = Vec::new();
    let allowed = plain > 0 && (yes || said_yes(ask(&format!("Update {}? [y/N] ", plural(plain)))));
    for one in &plan.ready {
        let name = one.entry.name.clone();
        let approved = match &one.changed {
            None => allowed,
            Some(changed) => {
                if !terminal {
                    done.failed.push(Warning {
                        name: name.clone(),
                        reason: format!(
                            "its repository or author changed since you installed it, and --yes does not cover that. Run `dutchman module update {name}` in a terminal to decide."
                        ),
                    });
                    show(&format!(
                        "Not updated: {name}: its repository or author changed, and that needs your own answer at a terminal."
                    ));
                    continue;
                }
                let what = match (&changed.repository, &changed.author) {
                    (Some(_), Some(_)) => "repository and author",
                    (Some(_), None) => "repository",
                    _ => "author",
                };
                said_yes(ask(&format!(
                    "The {what} of {name} changed since you installed it. Update it anyway? [y/N] "
                )))
            }
        };
        if approved {
            go.push(one);
        } else {
            done.declined.push(name);
        }
    }
    for one in go {
        let name = &one.entry.name;
        match install(world, one, folder) {
            Ok(installed) => {
                show(&finished(one, &installed));
                done.updated.push((one.clone(), installed));
            }
            Err(why) => {
                show(&format!(
                    "Could not update {name}: {why} The version you had is still in place."
                ));
                done.failed.push(Warning {
                    name: name.clone(),
                    reason: why,
                });
            }
        }
    }
    Ok(done)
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
    let Some((count, unit)) = age_parts(seconds) else {
        return "less than a minute".into();
    };
    let unit = match unit {
        AgeUnit::Minute => "minute",
        AgeUnit::Hour => "hour",
        AgeUnit::Day => "day",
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
