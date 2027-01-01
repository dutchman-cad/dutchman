//! The MCP tools for assemblies: the parts, instances, and joints of one, and the feature history
//! of one of its parts. Both read what `module export` writes, from a private temporary folder. The
//! folder of the last assembly is kept for the next question (see [`reuse`]). They start no program.
//! Text from the file is data, so it is cleaned like the replies of the other module tools.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::module_tools::{clipped, finish, scrub, within, Form};
use super::{count, flag, only, path, Arguments, MAX_MESSAGE};
use crate::modules::{MANIFEST, READ_CANCELED};
use reuse::Store;

#[path = "mcp_assembly_reuse.rs"]
mod reuse;

/// The export this server keeps.
static STORE: Store = Store::new();

/// The schema name of `assembly_structure` with `summary`.
pub const SUMMARY_SCHEMA: &str = "dutchman.assembly-summary/1";
/// The most bytes the parts of a summary take, the reasons, and the notes. What is over them is
/// counted.
const PARTS_BUDGET: usize = MAX_MESSAGE / 2;
const REASONS_BUDGET: usize = MAX_MESSAGE / 4;
const NOTES_BUDGET: usize = MAX_MESSAGE / 16;
/// The longest part id from a request that an error repeats, in characters.
const MAX_SHOWN: usize = 80;

/// The most materials the summary lists for one part. The others are counted.
const MAX_MATERIALS: usize = 20;
/// What a note of the export is about when it says why a material is not on a body.
const MATERIAL: &str = "material";

const JOINTS_OF_HELP: &str = "joints_of must be the id of an instance, such as instance-1";
const PART_HELP: &str = "part must be the id of a part, such as part-1. For a part inside a sub-assembly, join the ids from the top down with /, such as part-1/part-2.";

pub fn tools() -> Vec<Value> {
    let input = json!({"type": "string", "description": "Absolute path of an assembly file. A file that holds one part is refused: use design_history for it."});
    vec![
        json!({
            "name": "assembly_structure",
            "title": "Read the parts and joints of an assembly",
            "description": "Read one assembly file and return which parts it has, where each instance is placed, and its joints, as dutchman.assembly/1 (docs/module-assembly.md). What is not known is null or `unread` with a reason. Start with summary: it counts the instances of each part over all levels, says what each part is made of, and counts the joints per type and each reason why something is `unread`. It also says what was dropped. Then ask for a range of instances or of joints (counting from 1), for the joints of one instance, or for all of it. The first question about a file can take minutes for a large assembly. What was read usually stays in a private temporary folder until 15 minutes pass without a question, so the next one is quick while the files are unchanged. Starts no program. LOCAL USE ONLY: the reply holds the file's private names and paths.",
            "inputSchema": {"type": "object", "properties": {
                "input": input,
                "part": {"type": "string", "description": "The id of a sub-assembly, to read that one instead of the whole assembly: such as part-1, or part-1/part-2 for one inside part-1. The summary has these ids."},
                "summary": {"type": "boolean", "default": false, "description": "Return dutchman.assembly-summary/1 instead. Not with a range or joints_of."},
                "instances_from": {"type": "integer", "minimum": 1, "description": "The first instance to return, counting from 1 (default 1). The parts they use come with them. Only the joints you ask for come too; the reply names the others that join these instances. Read those with joints_of."},
                "instances_to": {"type": "integer", "minimum": 1, "description": "The last instance to return (default: the last one)."},
                "joints_from": {"type": "integer", "minimum": 1, "description": "The first joint to return, counting from 1 (default 1). The instances they join, and the parts those use, come with them."},
                "joints_to": {"type": "integer", "minimum": 1, "description": "The last joint to return (default: the last one)."},
                "joints_of": {"type": "string", "description": "The id of an instance, such as instance-3: return only the joints that join it, or something inside it. joints_from and joints_to then count these joints. An `unread` joint names no instance, so it is not among them; the reply counts those."}
            }, "required": ["input"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "openWorldHint": false}
        }),
        json!({
            "name": "assembly_part_history",
            "title": "Read the feature history of a part in an assembly",
            "description": "Read one assembly file and return the feature history of one of its parts as dutchman.history/1 (docs/module-history.md), whole, for a range of steps, or as a summary, like design_history. Some files keep one history for the whole design. Such a part has `state` none with the reason: leave part out to read the history of the assembly file itself, which holds every step. What was assumed or left out while the files were read is in the notes of that history too, and notes_of_file counts them. It uses what assembly_structure read, and keeps what it reads in the same way. Starts no program. LOCAL USE ONLY: the reply holds the file's private names.",
            "inputSchema": {"type": "object", "properties": {
                "input": input,
                "part": {"type": "string", "description": "The id of the part, from assembly_structure: such as part-1, or part-1/part-2 for a part inside the sub-assembly part-1. Without it, the history of the assembly file itself."},
                "summary": {"type": "boolean", "default": false, "description": "Return dutchman.history-summary/1 instead: the steps per kind and each `unread` step with its reason. Not with from or to."},
                "from": {"type": "integer", "minimum": 1, "description": "The first step to return, counting from 1 (default 1)."},
                "to": {"type": "integer", "minimum": 1, "description": "The last step to return (default: the last one)."}
            }, "required": ["input"], "additionalProperties": false},
            "annotations": {"readOnlyHint": true, "destructiveHint": false, "openWorldHint": false}
        }),
    ]
}

/// `canceled` is set when the client takes the request back.
pub fn assembly_structure(arguments: &Arguments, canceled: &AtomicBool) -> Result<Value, String> {
    structure(&STORE, arguments, canceled)
}

/// `canceled` is set when the client takes the request back.
pub fn assembly_part_history(
    arguments: &Arguments,
    canceled: &AtomicBool,
) -> Result<Value, String> {
    part_history(&STORE, arguments, canceled)
}

/// Removes the kept export when it had no question for too long. Returns how long it may still
/// stay, or None when nothing is kept.
pub fn expire() -> Option<Duration> {
    STORE.expire()
}

/// Removes the kept export: the server ends.
pub fn forget() {
    STORE.forget();
}

fn structure(store: &Store, arguments: &Arguments, canceled: &AtomicBool) -> Result<Value, String> {
    only(
        arguments,
        &[
            "input",
            "part",
            "summary",
            "instances_from",
            "instances_to",
            "joints_from",
            "joints_to",
            "joints_of",
        ],
    )?;
    let input = path(arguments, "input")?;
    let part = part_ids(arguments)?;
    let summary = flag(arguments, "summary", false)?;
    let cut = Cut::of(arguments)?;
    if summary && cut.is_asked() {
        return Err(
            "summary cannot be combined with a range of instances or joints, or with joints_of"
                .to_owned(),
        );
    }
    with_export(store, &input, canceled, |root| {
        structure_of(root, &part, summary, &cut)
    })
}

/// The reply of `assembly_structure` from the exported folder `root`.
fn structure_of(root: &Path, part: &[String], summary: bool, cut: &Cut) -> Result<Value, String> {
    let folder = folder_of(root, part)?;
    let Some(document) = named(&folder, "assembly")? else {
        return Err(format!(
            "{} is one part, not a sub-assembly. Use assembly_part_history for its feature history.",
            shown(part)
        ));
    };
    let mut reply = if summary {
        summarize(root, &folder, &document, part)?
    } else if cut.is_asked() {
        select(&document, cut)?
    } else {
        document
    };
    scrub(&mut reply);
    finish(&mut reply, &[("part", asked_part(part))]);
    within(
        reply,
        "assembly",
        "Ask for the summary, or for fewer rows with instances_from and instances_to or with joints_from and joints_to.",
    )
}

fn part_history(
    store: &Store,
    arguments: &Arguments,
    canceled: &AtomicBool,
) -> Result<Value, String> {
    only(arguments, &["input", "part", "summary", "from", "to"])?;
    let input = path(arguments, "input")?;
    let part = part_ids(arguments)?;
    let form = Form::of(arguments)?;
    with_export(store, &input, canceled, |root| {
        history_of(root, &part, &form)
    })
}

/// The reply of `assembly_part_history` from the exported folder `root`.
fn history_of(root: &Path, part: &[String], form: &Form) -> Result<Value, String> {
    let folder = folder_of(root, part)?;
    let history = named(&folder, "history")?
        .ok_or_else(|| "the export names no history for this part".to_owned())?;
    // The export keeps what was said while the files were read in one place, also what is about this
    // part: the history of the assembly file.
    let notes_of_file = if part.is_empty() {
        Value::Null
    } else {
        named(root, "history")?.map_or(Value::Null, |file| json!(rows(&file, "notes").len()))
    };
    form.reply(
        history,
        &[("part", asked_part(part)), ("notes_of_file", notes_of_file)],
    )
}

/// Hands the exported folder of the assembly at `input` to `read`. A cancel ends the export before
/// the next part.
fn with_export<T>(
    store: &Store,
    input: &Path,
    canceled: &AtomicBool,
    read: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    let go_on = || {
        if canceled.load(Ordering::Relaxed) {
            Err(READ_CANCELED.to_owned())
        } else {
            Ok(())
        }
    };
    store.with(input, &go_on, read)
}

// ---------------------------------------------------------------------------------------------
// Arguments

/// The ids that lead to the part a request names, from the top down. None for the assembly itself.
fn part_ids(arguments: &Arguments) -> Result<Vec<String>, String> {
    match arguments.get("part") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(text)) => {
            let ids: Vec<String> = text.split('/').map(str::to_owned).collect();
            if ids.iter().any(String::is_empty) {
                return Err(PART_HELP.to_owned());
            }
            Ok(ids)
        }
        Some(_) => Err(PART_HELP.to_owned()),
    }
}

fn asked_part(part: &[String]) -> Value {
    if part.is_empty() {
        Value::Null
    } else {
        json!(part.join("/"))
    }
}

/// The part a request names, short enough for a message.
fn shown(part: &[String]) -> String {
    if part.is_empty() {
        return "this file".to_owned();
    }
    short(&part.join("/"))
}

fn short(id: &str) -> String {
    id.chars().take(MAX_SHOWN).collect()
}

/// Which rows of an assembly a request asks for. Nothing asked for is all of them.
#[derive(Default)]
struct Cut {
    instances: Option<Asked>,
    joints: Option<Asked>,
    /// Only the joints that join this instance. `joints` counts them.
    joints_of: Option<String>,
}

impl Cut {
    fn of(arguments: &Arguments) -> Result<Self, String> {
        let joints_of = match arguments.get("joints_of") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
            Some(_) => return Err(JOINTS_OF_HELP.to_owned()),
        };
        Ok(Self {
            instances: Asked::of(arguments, "instances")?,
            joints: Asked::of(arguments, "joints")?,
            joints_of,
        })
    }

    fn is_asked(&self) -> bool {
        self.instances.is_some() || self.joints.is_some() || self.joints_of.is_some()
    }
}

/// A range of rows, counting from 1. An end that is not given is open.
#[derive(Clone, Copy)]
struct Asked {
    from: Option<usize>,
    to: Option<usize>,
}

impl Asked {
    fn of(arguments: &Arguments, what: &str) -> Result<Option<Self>, String> {
        let end = |side: &str| {
            count(arguments, &format!("{what}_{side}")).map(|n| n.map(NonZeroUsize::get))
        };
        let (from, to) = (end("from")?, end("to")?);
        Ok((from.is_some() || to.is_some()).then_some(Self { from, to }))
    }

    /// The rows this range names, and what the reply says about it.
    fn rows<'a, T>(self, all: &'a [T], what: &str) -> Result<(&'a [T], Value), String> {
        let total = all.len();
        let first = self.from.unwrap_or(1);
        if first > total {
            return Err(format!(
                "{what}_from is {first}, and there are {total} {what}"
            ));
        }
        let last = self.to.unwrap_or(total).min(total);
        if last < first {
            return Err(format!(
                "{what}_to ({last}) must not be below {what}_from ({first})"
            ));
        }
        let rows = all.get(first.saturating_sub(1)..last).unwrap_or_default();
        Ok((rows, json!({"from": first, "to": last, "of": total})))
    }
}

// ---------------------------------------------------------------------------------------------
// The exported folder

fn read_json(path: &Path) -> Result<Value, String> {
    let bytes =
        std::fs::read(path).map_err(|err| format!("the export could not be read back: {err}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|err| format!("the export could not be read back: {err}"))
}

/// The document that the manifest of `folder` names under `key`, if it names one.
fn named(folder: &Path, key: &str) -> Result<Option<Value>, String> {
    let manifest = read_json(&folder.join(MANIFEST))?;
    text(&manifest, key)
        .map(|name| read_json(&folder.join(name)))
        .transpose()
}

/// The folder of the part that `ids` lead to. An id is only compared with the ids of the export,
/// never used as a path.
fn folder_of(root: &Path, ids: &[String]) -> Result<PathBuf, String> {
    let mut folder = root.to_path_buf();
    for (depth, id) in ids.iter().enumerate() {
        let above = ids.get(..depth).unwrap_or_default();
        let here = ids.get(..=depth).unwrap_or(ids);
        let Some(document) = named(&folder, "assembly")? else {
            return Err(format!(
                "{} is one part, not a sub-assembly, so there is no part {} in it",
                shown(above),
                shown(here)
            ));
        };
        let row = rows(&document, "parts")
            .iter()
            .find(|row| text(row, "id") == Some(id.as_str()))
            .ok_or_else(|| {
                format!(
                    "this assembly has no part {}. Call assembly_structure with summary for the ids.",
                    shown(here)
                )
            })?;
        let Some(inner) = text(row, "folder") else {
            return Err(format!(
                "{} could not be read: {}",
                shown(here),
                text(row, "reason").unwrap_or("no reason is given")
            ));
        };
        folder = folder.join(inner);
    }
    Ok(folder)
}

fn rows<'a>(document: &'a Value, key: &str) -> &'a [Value] {
    document
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

fn is_unread(row: &Value) -> bool {
    text(row, "state") == Some("unread")
}

// ---------------------------------------------------------------------------------------------
// A range

/// The assembly with only the instances and joints asked for, the instances those joints join, and
/// the parts all these instances use. `range` says what was cut.
fn select(document: &Value, cut: &Cut) -> Result<Value, String> {
    let all_instances = rows(document, "instances");
    let all_joints = rows(document, "joint_list");
    // The joints that `joints_from` and `joints_to` count.
    let counted: Vec<&Value> = match &cut.joints_of {
        Some(id) => {
            if !all_instances
                .iter()
                .any(|row| text(row, "id") == Some(id.as_str()))
            {
                return Err(format!(
                    "this assembly has no instance {}. Its instances have ids such as instance-1.",
                    short(id)
                ));
            }
            all_joints
                .iter()
                .filter(|row| joined(row).any(|other| other == id.as_str()))
                .collect()
        }
        None => all_joints.iter().collect(),
    };
    let none = |total: usize| json!({"from": null, "to": null, "of": total});
    let (asked_instances, instance_range) = match cut.instances {
        Some(asked) => asked.rows(all_instances, "instances")?,
        None => (&[][..], none(all_instances.len())),
    };
    let every = Asked {
        from: None,
        to: None,
    };
    let (asked_joints, joint_range) = match (cut.joints, &cut.joints_of) {
        (Some(asked), _) => asked.rows(&counted, "joints")?,
        (None, Some(_)) if !counted.is_empty() => every.rows(&counted, "joints")?,
        (None, _) => (&[][..], none(counted.len())),
    };

    let mut asked: BTreeSet<&str> = asked_instances
        .iter()
        .filter_map(|row| text(row, "id"))
        .collect();
    asked.extend(cut.joints_of.as_deref());
    let mut kept = asked.clone();
    kept.extend(asked_joints.iter().copied().flat_map(joined));
    let instances: Vec<&Value> = all_instances
        .iter()
        .filter(|row| text(row, "id").is_some_and(|id| kept.contains(id)))
        .collect();
    let used: BTreeSet<&str> = instances
        .iter()
        .filter_map(|row| text(row, "part"))
        .collect();
    let parts: Vec<&Value> = rows(document, "parts")
        .iter()
        .filter(|row| text(row, "id").is_some_and(|id| used.contains(id)))
        .collect();
    let listed: BTreeSet<&str> = asked_joints
        .iter()
        .filter_map(|row| text(row, "id"))
        .collect();
    let joints_outside: Vec<&str> = all_joints
        .iter()
        .filter(|row| joined(row).any(|id| asked.contains(id)))
        .filter_map(|row| text(row, "id"))
        .filter(|id| !listed.contains(id))
        .collect();
    // A path belongs to the instance it starts at.
    let paths = |key: &str| -> Vec<&Value> {
        rows(document, key)
            .iter()
            .filter(|path| {
                path.get(0)
                    .and_then(Value::as_str)
                    .is_some_and(|id| kept.contains(id))
            })
            .collect()
    };

    let mut out = document.as_object().cloned().unwrap_or_default();
    out.insert("held".to_owned(), json!(paths("held")));
    out.insert("grounded".to_owned(), json!(paths("grounded")));
    out.insert("parts".to_owned(), json!(parts));
    out.insert("instances".to_owned(), json!(instances));
    out.insert("joint_list".to_owned(), json!(asked_joints));
    out.insert(
        "range".to_owned(),
        json!({
            "instances": instance_range,
            "joints": joint_range,
            "joints_of": cut.joints_of,
            "joints_outside": joints_outside,
            "joints_in_all": all_joints.len(),
            // These name no instance, so nothing here can say whether they join one of these.
            "joints_unread_in_all": all_joints.iter().filter(|row| is_unread(row)).count(),
            "parts_in_all": rows(document, "parts").len(),
            "held_in_all": rows(document, "held").len(),
            "grounded_in_all": rows(document, "grounded").len(),
        }),
    );
    Ok(Value::Object(out))
}

/// The instances of this assembly that a joint joins: the first id of each side's path. A side
/// that is the assembly itself has none, and neither has an `unread` joint.
fn joined(joint: &Value) -> impl Iterator<Item = &str> {
    ["/first/instance/0", "/second/instance/0"]
        .into_iter()
        .filter_map(move |side| joint.pointer(side).and_then(Value::as_str))
}

// ---------------------------------------------------------------------------------------------
// The summary

/// How often something is placed over all levels, how many of those are not visible, and how many
/// have no placement.
#[derive(Clone, Copy, Default)]
struct Times {
    total: u64,
    hidden: u64,
    not_placed: u64,
}

impl Times {
    fn add(&mut self, other: Self) {
        self.total = self.total.saturating_add(other.total);
        self.hidden = self.hidden.saturating_add(other.hidden);
        self.not_placed = self.not_placed.saturating_add(other.not_placed);
    }
}

/// One part of the summary: every entry with its identity, on any level.
struct Part {
    id: String,
    name: Value,
    kind: Value,
    state: Value,
    reason: Option<Value>,
    times: Times,
    /// `None` for a sub-assembly, and for a part we could not read.
    made: Option<Made>,
}

/// What the bodies of one part are made of, as far as the design states it.
#[derive(Default)]
struct Made {
    /// Each different material.
    materials: Vec<Value>,
    /// How many bodies have none.
    without: usize,
}

impl Made {
    fn of(history: &Value) -> Self {
        let mut made = Self::default();
        for body in rows(history, "bodies") {
            let Some(material) = body.get("material").filter(|stated| stated.is_object()) else {
                made.without = made.without.saturating_add(1);
                continue;
            };
            let row = json!({
                "name": clipped(material.get("name")),
                "density": material.get("density"),
            });
            if !made.materials.contains(&row) {
                made.materials.push(row);
            }
        }
        made
    }
}

#[derive(Default)]
struct Tally {
    /// In the order they are first met.
    parts: Vec<Part>,
    by_identity: BTreeMap<String, usize>,
    instances: Times,
    sub_assemblies: u64,
    without_part: u64,
    joints: u64,
    joints_unread: u64,
    suppressed: u64,
    suppression_not_stated: u64,
    types: BTreeMap<String, u64>,
    held: u64,
    grounded: u64,
    /// Why something is `unread`, by what it is and the reason.
    reasons: BTreeMap<(&'static str, String), u64>,
}

impl Tally {
    /// Counts one assembly that is placed as `placed` says, and everything below it. `above` is its
    /// id, or empty for the one that was asked for.
    fn walk(
        &mut self,
        folder: &Path,
        document: &Value,
        above: &str,
        placed: Times,
    ) -> Result<(), String> {
        let mut used: BTreeMap<&str, Times> = BTreeMap::new();
        for row in rows(document, "instances") {
            let unread = is_unread(row);
            let times = Times {
                total: placed.total,
                // Something inside a hidden sub-assembly isn't shown either.
                hidden: if row.get("visible") == Some(&json!(false)) {
                    placed.total
                } else {
                    placed.hidden
                },
                // Nor do we know where something is when we don't know where its sub-assembly is.
                not_placed: if unread {
                    placed.total
                } else {
                    placed.not_placed
                },
            };
            self.instances.add(times);
            if unread {
                self.unread("instance", row, placed.total);
            }
            match text(row, "part") {
                Some(part) => used.entry(part).or_default().add(times),
                None => self.without_part = self.without_part.saturating_add(placed.total),
            }
        }
        for row in rows(document, "joint_list") {
            self.joint(row, placed.total);
        }
        let paths = |key: &str| {
            u64::try_from(rows(document, key).len())
                .unwrap_or(u64::MAX)
                .saturating_mul(placed.total)
        };
        self.held = self.held.saturating_add(paths("held"));
        self.grounded = self.grounded.saturating_add(paths("grounded"));

        for row in rows(document, "parts") {
            let own = text(row, "id").unwrap_or_default();
            let id = if above.is_empty() {
                own.to_owned()
            } else {
                format!("{above}/{own}")
            };
            let times = used.get(own).copied().unwrap_or_default();
            if is_unread(row) {
                self.unread("part", row, 1);
            }
            let is_assembly = text(row, "kind") == Some("assembly");
            let inner = text(row, "folder").map(|inner| folder.join(inner));
            let mut made = None;
            if let Some(inner) = &inner {
                let history = named(inner, "history")?.unwrap_or(Value::Null);
                self.materials_left_out(&history);
                if !is_assembly {
                    made = Some(Made::of(&history));
                }
            }
            self.part(row, &id, times, made);
            if !is_assembly {
                continue;
            }
            self.sub_assemblies = self.sub_assemblies.saturating_add(times.total);
            // The export nests only so deep, so this does too.
            if let Some(inner) = &inner {
                if let Some(document) = named(inner, "assembly")? {
                    self.walk(inner, &document, &id, times)?;
                }
            }
        }
        Ok(())
    }

    /// Adds a part's entry. Two entries with one identity are one part, on any level.
    fn part(&mut self, row: &Value, id: &str, times: Times, made: Option<Made>) {
        let identity = text(row, "identity");
        let known = identity
            .and_then(|identity| self.by_identity.get(identity))
            .copied()
            .and_then(|at| self.parts.get_mut(at));
        let entry = |times: Times| Part {
            id: id.to_owned(),
            name: clipped(row.get("name")),
            kind: row.get("kind").cloned().unwrap_or(Value::Null),
            state: row.get("state").cloned().unwrap_or(Value::Null),
            reason: is_unread(row).then(|| clipped(row.get("reason"))),
            times,
            made,
        };
        if let Some(known) = known {
            known.times.add(times);
            // One copy can be over the export's limits and another not: name the one we can read.
            if known.reason.is_some() && !is_unread(row) {
                *known = entry(known.times);
            }
            return;
        }
        if let Some(identity) = identity {
            self.by_identity
                .insert(identity.to_owned(), self.parts.len());
        }
        self.parts.push(entry(times));
    }

    fn joint(&mut self, row: &Value, times: u64) {
        self.joints = self.joints.saturating_add(times);
        let kind = text(row, "type").unwrap_or("other");
        let count = self.types.entry(kind.to_owned()).or_insert(0);
        *count = count.saturating_add(times);
        match row.get("suppressed").and_then(Value::as_bool) {
            Some(true) => self.suppressed = self.suppressed.saturating_add(times),
            Some(false) => {}
            None => {
                self.suppression_not_stated = self.suppression_not_stated.saturating_add(times);
            }
        }
        if is_unread(row) {
            self.joints_unread = self.joints_unread.saturating_add(times);
            self.unread("joint", row, times);
        }
    }

    fn unread(&mut self, what: &'static str, row: &Value, times: u64) {
        self.because(
            what,
            text(row, "reason").unwrap_or("no reason is given"),
            times,
        );
    }

    /// Counts the materials a history says the file states and no body has.
    fn materials_left_out(&mut self, history: &Value) {
        for note in rows(history, "notes") {
            if text(note, "about") == Some(MATERIAL) {
                self.because(
                    MATERIAL,
                    text(note, "message").unwrap_or("no reason is given"),
                    1,
                );
            }
        }
    }

    fn because(&mut self, what: &'static str, reason: &str, times: u64) {
        let count = self.reasons.entry((what, reason.to_owned())).or_insert(0);
        *count = count.saturating_add(times);
    }
}

/// The `dutchman.assembly-summary/1` of the assembly in `folder`, which `part` leads to from the
/// exported folder `root`.
fn summarize(
    root: &Path,
    folder: &Path,
    document: &Value,
    part: &[String],
) -> Result<Value, String> {
    let mut tally = Tally::default();
    let once = Times {
        total: 1,
        ..Times::default()
    };
    // The ids go from the top assembly down, so they work as `part` in the next request.
    tally.walk(folder, document, &part.join("/"), once)?;
    // What was left out while the files were read is said in one place, also for the files of the
    // sub-assemblies: the history of the assembly file. So a sub-assembly's summary has it all too.
    let file = named(root, "history")?.unwrap_or(Value::Null);
    tally.materials_left_out(&file);
    if !part.is_empty() {
        let own = named(folder, "history")?.unwrap_or(Value::Null);
        tally.materials_left_out(&own);
    }

    let unread_parts = tally
        .parts
        .iter()
        .filter(|part| part.reason.is_some())
        .count();
    let parts_total = tally.parts.len();
    let parts: Vec<Value> = tally.parts.into_iter().map(part_row).collect();
    let (parts, parts_left) = fitting(parts, PARTS_BUDGET);

    let mut reasons: Vec<((&str, String), u64)> = tally.reasons.into_iter().collect();
    // The sort is stable, so reasons with the same count stay in the order of the map.
    reasons.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let reasons: Vec<Value> = reasons
        .into_iter()
        .map(|((of, reason), count)| {
            json!({"of": of, "reason": clipped(Some(&json!(reason))), "count": count})
        })
        .collect();
    let (reasons, reasons_left) = fitting(reasons, REASONS_BUDGET);

    // This is the only place that names what `assembly.json` has no row for, such as a component that
    // SolidWorks suppresses.
    let left_out: Vec<Value> = rows(&file, "notes")
        .iter()
        .filter(|note| text(note, "severity") == Some("dropped"))
        .map(|note| {
            json!({"about": clipped(note.get("about")), "message": clipped(note.get("message"))})
        })
        .collect();
    let (left_out, left_out_left) = fitting(left_out, NOTES_BUDGET);

    Ok(json!({
        "schema": SUMMARY_SCHEMA,
        "name": clipped(document.get("name")),
        "source": document.get("source"),
        "parts": {"total": parts_total, "unread": unread_parts},
        "part_list": parts,
        "parts_not_listed": parts_left,
        "instances": {
            "total": tally.instances.total,
            "of_sub_assemblies": tally.sub_assemblies,
            "hidden": tally.instances.hidden,
            "not_placed": tally.instances.not_placed,
            "without_part": tally.without_part,
        },
        "joints": {
            // The words of `assembly.json`: finding none doesn't prove that there are none.
            "state": if tally.joints == 0 { "not_described" } else { "in_joint_list" },
            "total": tally.joints,
            "types": tally.types,
            "unread": tally.joints_unread,
            "suppressed": tally.suppressed,
            "suppression_not_stated": tally.suppression_not_stated,
        },
        "held": tally.held,
        "grounded": tally.grounded,
        "unread": reasons,
        "unread_not_listed": reasons_left,
        "dropped": left_out,
        "dropped_not_listed": left_out_left,
    }))
}

fn part_row(part: Part) -> Value {
    let mut row = Map::new();
    row.insert("id".to_owned(), json!(part.id));
    row.insert("name".to_owned(), part.name);
    row.insert("kind".to_owned(), part.kind);
    row.insert("state".to_owned(), part.state);
    if let Some(reason) = part.reason {
        row.insert("reason".to_owned(), reason);
    }
    row.insert("instances".to_owned(), json!(part.times.total));
    row.insert("hidden".to_owned(), json!(part.times.hidden));
    row.insert("not_placed".to_owned(), json!(part.times.not_placed));
    let (materials, more, without) = match part.made {
        Some(made) => {
            let more = made.materials.len().saturating_sub(MAX_MATERIALS);
            let listed: Vec<Value> = made.materials.into_iter().take(MAX_MATERIALS).collect();
            (json!(listed), json!(more), json!(made.without))
        }
        None => (Value::Null, Value::Null, Value::Null),
    };
    row.insert("materials".to_owned(), materials);
    row.insert("materials_not_listed".to_owned(), more);
    row.insert("bodies_without_material".to_owned(), without);
    Value::Object(row)
}

/// The first rows that fit in `budget` bytes, and how many are left over.
fn fitting(rows: Vec<Value>, budget: usize) -> (Vec<Value>, usize) {
    let total = rows.len();
    let mut size = 0_usize;
    let kept: Vec<Value> = rows
        .into_iter()
        .take_while(|row| {
            size = size.saturating_add(row.to_string().len()).saturating_add(1);
            size <= budget
        })
        .collect();
    let left = total.saturating_sub(kept.len());
    (kept, left)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
#[path = "mcp_assembly_tests.rs"]
mod tests;
