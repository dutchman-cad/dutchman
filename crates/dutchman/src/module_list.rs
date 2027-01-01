//! The list of community modules, and installing and removing one from it.
//!
//! A module is a separate program, `dutchman-<name>`, made by someone else. It runs with all of
//! the person's rights. The list is one public file on GitHub (see [`LIST_URL`]); this file reads
//! it as untrusted input, checks a download against the list before anything is unpacked or
//! run, and keeps a record of what it installed so it removes only that.
//!
//! Nothing here prints. The functions return data and the command line (`cli.rs`) words it. The
//! network, the clock, and the module's own `info` answer come through [`World`], so tests need
//! none of them.

mod cli;

pub use cli::{
    run_info, run_install, run_list, run_remove, run_update, InfoArgs, InstallArgs, ListArgs,
    RemoveArgs, UpdateArgs,
};

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use dutchman_core::module_host::{self, ModuleInfo};
use dutchman_core::module_package::{self, ArchiveError, PLATFORMS};
use serde::de::{Deserialize, Deserializer, Error as _, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{json, Map, Value};

/// Where the list lives. The only place the list's address is written.
pub const LIST_URL: &str = "https://raw.githubusercontent.com/dutchman-cad/modules/main/index.json";
/// The list's schema.
pub const SCHEMA: &str = "dutchman.module-list/1";
/// The schema of the record of what we installed.
pub const INSTALLED_SCHEMA: &str = "dutchman.modules-installed/1";
/// The record's file name, in the modules folder.
pub const INSTALLED_FILE: &str = "modules-installed.json";
/// The schema of the copy of the list we keep.
const CACHE_SCHEMA: &str = "dutchman.module-list-cache/1";
/// The copy's file name, in Dutchman's cache folder.
const CACHE_FILE: &str = "module-list.json";
/// Set to anything but empty or `0` to turn these downloads off.
pub const NO_DOWNLOADS: &str = "DUTCHMAN_NO_DOWNLOADS";

/// The most bytes of the list we read.
pub const MAX_INDEX: u64 = 4 << 20;
/// The most modules in the list.
pub const MAX_ENTRIES: usize = 2000;
/// The most bytes of one program, as for the Electronics updater.
pub const MAX_PROGRAM: u64 = module_package::MAX_PROGRAM;
/// The most bytes of our own small files (the record, the saved copy of the list).
const MAX_SMALL: u64 = 6 << 20;
const MAX_RECORDS: usize = 2000;
const MAX_NOTES: usize = 20;

/// As for the names of modules.
const MAX_NAME: usize = 40;
const MAX_DISPLAY: usize = 80;
const MAX_DESCRIPTION: usize = 500;
const MAX_AUTHOR: usize = 100;
const MAX_LICENSE: usize = 64;
const MAX_URL: usize = 512;
const MAX_VERSION: usize = 64;
const MAX_EXTENSIONS: usize = 64;
/// As for the extensions a module names in `info`.
const MAX_EXTENSION: usize = 16;
const MAX_FILES: usize = 16;

/// Names that already mean something else to Dutchman: the Electronics module has its own
/// updater, and the others are programs a person may already have beside Dutchman.
const RESERVED: [&str; 12] = [
    "electronics",
    "print",
    "printers",
    "pilot",
    "fixtures",
    "gui",
    "sync",
    "mcp",
    "serve",
    "web",
    "convert",
    "module",
];

/// A module's version, as the list and `info` give it (SemVer).
pub type Version = semver::Version;

/// What the list says about who stands behind a module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Made and released by the Dutchman project.
    Official,
    /// Made by someone else; its entry follows the list's rules.
    Community,
    /// Listed, and nothing more is claimed.
    Unverified,
}

impl Standing {
    /// The word the list and `--json` use.
    pub fn word(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::Community => "community",
            Self::Unverified => "unverified",
        }
    }
}

/// One download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    /// An https release asset of the entry's own repository.
    pub url: String,
    /// The SHA-256 of the download, as 64 lowercase hex digits.
    pub sha256: String,
    /// The download's size in bytes.
    pub size: u64,
}

/// One module on the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub display_name: String,
    pub description: String,
    pub author: String,
    pub repository: String,
    pub license: String,
    pub standing: Standing,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub interface: u64,
    pub version: semver::Version,
    /// The downloads, by platform id (only the platforms this Dutchman knows).
    pub files: BTreeMap<String, Asset>,
    /// Why the module was withdrawn, when it was.
    pub withdrawn: Option<String>,
    /// Whether it takes an assembly. `None` when the entry does not say.
    pub assemblies: Option<bool>,
    /// An https page with help for the module, when the entry names one.
    pub help: Option<String>,
}

/// The usable entries of a list, and a note for each one left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    pub entries: Vec<Entry>,
    /// What to show about the entries left out: at most `MAX_NOTES`, and then how many more.
    pub notes: Vec<String>,
    /// The note of every entry left out whose name is one a module can have, by that name. Unlike
    /// `notes` it has no cap below the list's own, so no question about one module goes wrong.
    pub left_out: BTreeMap<String, String>,
}

/// A list, and where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub list: List,
    /// `Some(age in seconds)` when this is the copy we saved earlier, not a fresh one.
    pub saved_age: Option<u64>,
    /// Why a fresh copy was not used, when it was not.
    pub problem: Option<String>,
}

/// What this file needs from outside: the network, the clock, and a program's own `info`.
pub trait World {
    /// Writes the body of `url` to `out`; refuses a body longer than `limit` bytes.
    fn get(&self, url: &str, limit: u64, out: &mut dyn Write) -> Result<(), String>;
    /// Asks a program that was just unpacked for its `info`.
    fn info(&self, program: &Path, name: &str) -> Result<ModuleInfo, String>;
    /// Seconds since 1970.
    fn now(&self) -> u64;
}

/// The real network, clock, and programs.
pub struct Live;

impl World for Live {
    fn get(&self, url: &str, limit: u64, out: &mut dyn Write) -> Result<(), String> {
        http_get(url, limit, out)
    }

    fn info(&self, program: &Path, name: &str) -> Result<ModuleInfo, String> {
        module_host::info_just_written(program, name)
    }

    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_secs())
            .unwrap_or(0)
    }
}

/// Whether the person turned these downloads off.
pub fn downloads_off() -> bool {
    std::env::var_os(NO_DOWNLOADS).is_some_and(|value| !value.is_empty() && value != "0")
}

// ---------------------------------------------------------------------------------------------
// Reading the list

/// A JSON value, and the first field that is there twice in one object anywhere inside it.
///
/// Programs differ on which of the two counts, so an entry with one could show a person something
/// else than what Dutchman uses. Reading into a plain [`Value`] would hide it.
struct Once {
    value: Value,
    twice: Option<String>,
    /// For a list: `twice` of each item.
    items: Vec<Option<String>>,
}

impl Once {
    fn plain(value: Value) -> Self {
        Self {
            value,
            twice: None,
            items: Vec::new(),
        }
    }
}

impl<'de> Deserialize<'de> for Once {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(OnceVisitor)
    }
}

struct OnceVisitor;

impl<'de> Visitor<'de> for OnceVisitor {
    type Value = Once;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Once, E> {
        Ok(Once::plain(Value::Null))
    }

    fn visit_bool<E>(self, value: bool) -> Result<Once, E> {
        Ok(Once::plain(Value::from(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Once, E> {
        Ok(Once::plain(Value::from(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Once, E> {
        Ok(Once::plain(Value::from(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Once, E> {
        Ok(Once::plain(Value::from(value)))
    }

    fn visit_str<E>(self, value: &str) -> Result<Once, E> {
        Ok(Once::plain(Value::from(value)))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Once, A::Error> {
        let (mut values, mut items) = (Vec::new(), Vec::new());
        while let Some(item) = seq.next_element::<Once>()? {
            values.push(item.value);
            items.push(item.twice);
        }
        Ok(Once {
            value: Value::Array(values),
            twice: items.iter().flatten().next().cloned(),
            items,
        })
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Once, A::Error> {
        let mut fields = Map::new();
        let mut twice = None;
        while let Some(key) = map.next_key::<String>()? {
            let one = map.next_value::<Once>()?;
            twice = twice.or(one.twice);
            if fields.insert(key.clone(), one.value).is_some() && twice.is_none() {
                twice = Some(key);
            }
        }
        Ok(Once {
            value: Value::Object(fields),
            twice,
            items: Vec::new(),
        })
    }
}

/// The two fields of the list's file that count. Others are ignored.
struct Index {
    schema: Option<Value>,
    modules: Option<Once>,
}

impl<'de> Deserialize<'de> for Index {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(IndexVisitor)
    }
}

struct IndexVisitor;

impl<'de> Visitor<'de> for IndexVisitor {
    type Value = Index;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the list of modules")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Index, A::Error> {
        let mut index = Index {
            schema: None,
            modules: None,
        };
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "schema" if index.schema.is_none() => {
                    index.schema = Some(map.next_value::<Once>()?.value);
                }
                "modules" if index.modules.is_none() => {
                    index.modules = Some(map.next_value::<Once>()?);
                }
                "schema" | "modules" => {
                    return Err(A::Error::custom("a field is there twice"));
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(index)
    }
}

/// Whether a character can't be seen or changes how the text around it looks: control characters
/// (so terminal escape codes), direction marks, and blanks without a width. The schema and
/// `build-index.py` beside the list name the same ones.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{61c}'
                | '\u{180e}'
                | '\u{200b}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// True for text without a hidden character.
fn plain(text: &str) -> bool {
    !text.chars().any(hidden)
}

fn string(object: &Map<String, Value>, key: &str, max: usize) -> Result<String, String> {
    let text = object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("\"{key}\" is missing or is not text"))?;
    if text.trim().is_empty() {
        return Err(format!("\"{key}\" is empty"));
    }
    if text.len() > max {
        return Err(format!("\"{key}\" is longer than {max} bytes"));
    }
    if !plain(text) {
        return Err(format!(
            "\"{key}\" holds control characters or others that can't be seen"
        ));
    }
    Ok(text.to_owned())
}

/// Text that names something. Also without the joiners and blank letters some scripts need in
/// running text: with one, two names that differ would look the same.
fn label(object: &Map<String, Value>, key: &str, max: usize) -> Result<String, String> {
    let text = string(object, key, max)?;
    if text.contains([
        '\u{34f}', '\u{115f}', '\u{1160}', '\u{17b4}', '\u{17b5}', '\u{200c}', '\u{200d}',
        '\u{2800}', '\u{3164}', '\u{ffa0}',
    ]) {
        return Err(format!("\"{key}\" holds characters that can't be seen"));
    }
    Ok(text)
}

/// Whether `text` is an extension as the list writes one: lowercase and without its dot.
fn extension_fine(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_EXTENSION
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')
        && !text.starts_with('.')
        && !text.ends_with('.')
        && !text.contains("..")
}

fn extensions(object: &Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
    let items = object
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("\"{key}\" is missing or is not a list"))?;
    if items.len() > MAX_EXTENSIONS {
        return Err(format!("\"{key}\" has more than {MAX_EXTENSIONS} items"));
    }
    items
        .iter()
        .map(|item| {
            let text = item.as_str().unwrap_or("");
            if extension_fine(text) {
                Ok(text.to_owned())
            } else {
                Err(format!("\"{key}\" holds an extension that is not allowed"))
            }
        })
        .collect()
}

/// The owner and repository of `https://github.com/owner/repo`, and nothing else.
fn repository(text: &str) -> Result<(String, String), String> {
    let rest = text
        .strip_prefix("https://github.com/")
        .ok_or("\"repository\" must be an https://github.com/owner/repo address")?;
    let mut parts = rest.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err("\"repository\" must be an https://github.com/owner/repo address".into());
    };
    let owner_fine = !owner.is_empty()
        && owner.len() <= 39
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let repo_fine = !repo.is_empty()
        && repo.len() <= 100
        && repo != "."
        && repo != ".."
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if owner_fine && repo_fine {
        Ok((owner.to_owned(), repo.to_owned()))
    } else {
        Err("\"repository\" is not a GitHub owner and repository name".into())
    }
}

/// Checks that `text` is a plain https address on a named host: no user name, port, or number for
/// a host, and no host written in another script that could look like a known one.
fn web_page(text: &str) -> Result<(), String> {
    let refuse =
        || "\"help\" must be an https address of a page, like https://example.com/help".to_owned();
    let rest = text.strip_prefix("https://").ok_or_else(refuse)?;
    let end = rest.find('/').unwrap_or(rest.len());
    let (host, path) = rest.split_at_checked(end).ok_or_else(refuse)?;
    let labels: Vec<&str> = host.split('.').collect();
    let label_fine = |label: &&str| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !label.starts_with('-')
            && !label.ends_with('-')
            && !label.starts_with("xn--")
    };
    let host_fine = host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(label_fine)
        && labels
            .last()
            .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_lowercase()));
    let path_fine = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._~%+=&?#,:;@!*()-".contains(&b));
    if host_fine && path_fine {
        Ok(())
    } else {
        Err(refuse())
    }
}

/// Checks that `text` is a release asset of `owner/repo` on GitHub.
fn release_asset(text: &str, owner: &str, repo: &str) -> Result<(), String> {
    let refuse = || "a download is not a release file of the module's own repository".to_owned();
    if text.len() > MAX_URL || !text.starts_with("https://github.com/") {
        return Err(refuse());
    }
    let url = url::Url::parse(text).map_err(|_| refuse())?;
    // Parsing tidies a path (dots, backslashes); an address that changes was not plain.
    if url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || text.strip_prefix("https://github.com") != Some(url.path())
    {
        return Err(refuse());
    }
    let segments: Vec<&str> = url.path_segments().ok_or_else(refuse)?.collect();
    let [from, name, "releases", "download", tag, file] = segments.as_slice() else {
        return Err(refuse());
    };
    let word = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
            && text != "."
            && text != ".."
    };
    if from.eq_ignore_ascii_case(owner)
        && name.eq_ignore_ascii_case(repo)
        && word(tag)
        && word(file)
    {
        Ok(())
    } else {
        Err(refuse())
    }
}

fn files(
    object: &Map<String, Value>,
    owner: &str,
    repo: &str,
) -> Result<BTreeMap<String, Asset>, String> {
    let all = object
        .get("files")
        .and_then(Value::as_object)
        .ok_or("\"files\" is missing or is not an object")?;
    if all.is_empty() || all.len() > MAX_FILES {
        return Err("\"files\" must name between 1 and 16 platforms".into());
    }
    let mut kept = BTreeMap::new();
    for (platform, file) in all {
        // A platform this Dutchman does not know is ignored, so a newer list still works.
        if !PLATFORMS.contains(&platform.as_str()) {
            continue;
        }
        let file = file
            .as_object()
            .ok_or_else(|| format!("the file for {platform} is not an object"))?;
        let url = string(file, "url", MAX_URL).map_err(|why| format!("{platform}: {why}"))?;
        release_asset(&url, owner, repo)?;
        let sha256 = string(file, "sha256", 64).map_err(|why| format!("{platform}: {why}"))?;
        if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("{platform}: \"sha256\" is not 64 hex digits"));
        }
        let size = file
            .get("size")
            .and_then(Value::as_u64)
            .filter(|size| (1..=MAX_PROGRAM).contains(size))
            .ok_or_else(|| format!("{platform}: \"size\" is missing or out of range"))?;
        kept.insert(
            platform.clone(),
            Asset {
                url,
                sha256: sha256.to_ascii_lowercase(),
                size,
            },
        );
    }
    Ok(kept)
}

/// One entry of the list. A field it does not know is ignored, so a newer list still works with an
/// older Dutchman; a field it knows must follow the schema.
fn parse_entry(value: &Value) -> Result<Entry, String> {
    let object = value.as_object().ok_or("it is not an object")?;
    let name = string(object, "name", MAX_NAME)?;
    if !module_host::valid_name(&name) {
        return Err("its name is not one a module may have".into());
    }
    if RESERVED.contains(&name.as_str()) {
        return Err("its name is one Dutchman keeps for itself".into());
    }
    let license = string(object, "license", MAX_LICENSE)?;
    if !license
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-' | b' ' | b'(' | b')'))
    {
        return Err("\"license\" is not an SPDX license id".into());
    }
    let repository_text = string(object, "repository", MAX_URL)?;
    let (owner, repo) = repository(&repository_text)?;
    let standing = match object.get("standing").and_then(Value::as_str) {
        Some("official") => Standing::Official,
        Some("community") => Standing::Community,
        Some("unverified") => Standing::Unverified,
        _ => return Err("\"standing\" is not official, community, or unverified".into()),
    };
    let version_text = string(object, "version", MAX_VERSION)?;
    let version =
        semver::Version::parse(&version_text).map_err(|_| "\"version\" is not a SemVer version")?;
    let interface = object
        .get("interface")
        .and_then(Value::as_u64)
        .ok_or("\"interface\" is missing or is not a number")?;
    let withdrawn = match object.get("withdrawn") {
        None | Some(Value::Null) => None,
        Some(Value::Object(withdrawn)) => Some(string(withdrawn, "reason", MAX_DESCRIPTION)?),
        Some(_) => return Err("\"withdrawn\" is not an object".into()),
    };
    let files = match files(object, &owner, &repo) {
        Ok(files) => files,
        // Never installed again, and its release is often gone. Whoever has it still has to be
        // warned, so the entry stays without its downloads.
        Err(_) if withdrawn.is_some() => BTreeMap::new(),
        Err(why) => return Err(why),
    };
    // Both came later than the rest: an entry without them says nothing about them.
    let assemblies = match object.get("assemblies") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(takes)) => Some(*takes),
        Some(_) => return Err("\"assemblies\" is not true or false".into()),
    };
    let help = match object.get("help") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let page = string(object, "help", MAX_URL)?;
            web_page(&page)?;
            Some(page)
        }
    };
    Ok(Entry {
        display_name: label(object, "display_name", MAX_DISPLAY)?,
        description: string(object, "description", MAX_DESCRIPTION)?,
        author: label(object, "author", MAX_AUTHOR)?,
        reads: extensions(object, "reads")?,
        writes: extensions(object, "writes")?,
        files,
        name,
        repository: repository_text,
        license,
        standing,
        interface,
        version,
        withdrawn,
        assemblies,
        help,
    })
}

/// Reads the list. The whole list is refused when it is too large or is not this schema; a faulty
/// entry alone is left out, with a note, and the rest stays. Two entries with one name are both
/// left out, and so is an entry with a field that is there twice.
pub fn parse(bytes: &[u8]) -> Result<List, String> {
    if bytes.len() as u64 > MAX_INDEX {
        return Err("the list is larger than 4 MiB".into());
    }
    let index: Index =
        serde_json::from_slice(bytes).map_err(|_| "the list could not be read".to_owned())?;
    entries_of(&index)
}

/// The usable entries of a list that was read as JSON.
fn entries_of(index: &Index) -> Result<List, String> {
    if index.schema.as_ref().and_then(Value::as_str) != Some(SCHEMA) {
        return Err("the list is not in a form this Dutchman reads (wrong schema)".into());
    }
    let read = index.modules.as_ref().ok_or("the list has no modules")?;
    let modules = read.value.as_array().ok_or("the list has no modules")?;
    if modules.len() > MAX_ENTRIES {
        return Err(format!("the list has more than {MAX_ENTRIES} modules"));
    }
    // A name that appears twice cannot be told apart, so neither is used.
    let mut seen = BTreeSet::new();
    let mut twice = BTreeSet::new();
    for module in modules {
        if let Some(name) = module.get("name").and_then(Value::as_str) {
            if !seen.insert(name) {
                twice.insert(name);
            }
        }
    }
    let mut list = List::default();
    let mut omitted = 0usize;
    let mut note = |list: &mut List, name: Option<&str>, text: String| {
        if let Some(name) = name.filter(|name| module_host::valid_name(name)) {
            list.left_out.insert(name.to_owned(), text.clone());
        }
        if list.notes.len() < MAX_NOTES {
            list.notes.push(text);
        } else {
            omitted += 1;
        }
    };
    for (position, (module, twice_field)) in modules.iter().zip(&read.items).enumerate() {
        let name = module.get("name").and_then(Value::as_str);
        let label = match name {
            Some(name) if name.len() <= MAX_NAME && plain(name) => name.to_owned(),
            _ => format!("entry {}", position + 1),
        };
        if name.is_some_and(|name| twice.contains(name)) {
            note(
                &mut list,
                name,
                format!("{label} is listed more than once, so it was left out."),
            );
            continue;
        }
        if let Some(field) = twice_field {
            note(
                &mut list,
                name,
                format!(
                    "{label} was left out: its field \"{}\" is there twice.",
                    clean(field)
                ),
            );
            continue;
        }
        match parse_entry(module) {
            Ok(entry) => list.entries.push(entry),
            Err(why) => note(&mut list, name, format!("{label} was left out: {why}.")),
        }
    }
    if omitted > 0 {
        list.notes
            .push(format!("{omitted} more entries were left out."));
    }
    Ok(list)
}

// ---------------------------------------------------------------------------------------------
// Fetching the list, and the saved copy

/// Where the saved copy of the list is kept.
pub fn cache_file() -> Option<PathBuf> {
    if let Some(dir) = dutchman_telemetry::isolated_dir("cache") {
        return Some(dir.join(CACHE_FILE));
    }
    let env_path = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let folder = if cfg!(windows) {
        env_path("LOCALAPPDATA")?.join("Dutchman")
    } else if cfg!(target_os = "macos") {
        env_path("HOME")?.join("Library/Caches/Dutchman")
    } else {
        env_path("XDG_CACHE_HOME")
            .or_else(|| env_path("HOME").map(|home| home.join(".cache")))?
            .join("dutchman")
    };
    Some(folder.join(CACHE_FILE))
}

fn read_small(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_SMALL + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_SMALL).then_some(bytes)
}

fn save_copy(cache: Option<&Path>, now: u64, index: &[u8]) {
    let Some(path) = cache else { return };
    // The list goes in as it came, and it is JSON: it was read a moment ago. Written anew from
    // what was read, a field that is there twice would lose one, and the copy would hold an entry
    // the list itself does not have.
    let mut bytes =
        format!("{{\"schema\":\"{CACHE_SCHEMA}\",\"fetched\":{now},\"index\":").into_bytes();
    bytes.extend_from_slice(index);
    bytes.push(b'}');
    if let Some(folder) = path.parent() {
        if std::fs::create_dir_all(folder).is_err() {
            return;
        }
    }
    // A copy that cannot be saved only means no offline use later.
    let _ = dutchman_core::safe_output::write_own(path, &bytes);
}

#[derive(serde::Deserialize)]
struct SavedCopy {
    schema: String,
    fetched: u64,
    index: Index,
}

/// The saved copy and its age in seconds, when there is a usable one.
fn saved_copy(cache: Option<&Path>, now: u64) -> Option<(List, u64)> {
    let bytes = read_small(cache?)?;
    let copy: SavedCopy = serde_json::from_slice(&bytes).ok()?;
    if copy.schema != CACHE_SCHEMA {
        return None;
    }
    let list = entries_of(&copy.index).ok()?;
    Some((list, now.saturating_sub(copy.fetched)))
}

fn fresh_copy(world: &dyn World) -> Result<(Vec<u8>, List), String> {
    let mut bytes = Vec::new();
    world
        .get(LIST_URL, MAX_INDEX, &mut bytes)
        .map_err(|why| format!("We could not get the list of modules: {why}."))?;
    let list =
        parse(&bytes).map_err(|why| format!("We could not use the list of modules: {why}."))?;
    Ok((bytes, list))
}

/// Gets the list: a fresh copy when `online`, else (or when that fails) the copy saved last time.
pub fn load(world: &dyn World, cache: Option<&Path>, online: bool) -> Result<Listing, String> {
    let problem = if online {
        match fresh_copy(world) {
            Ok((bytes, list)) => {
                save_copy(cache, world.now(), &bytes);
                return Ok(Listing {
                    list,
                    saved_age: None,
                    problem: None,
                });
            }
            Err(why) => why,
        }
    } else {
        format!("Downloads are turned off ({NO_DOWNLOADS}).")
    };
    match saved_copy(cache, world.now()) {
        Some((list, age)) => Ok(Listing {
            list,
            saved_age: Some(age),
            problem: Some(problem),
        }),
        None => Err(format!(
            "{problem} There is no saved copy of the list to use instead."
        )),
    }
}

// ---------------------------------------------------------------------------------------------
// The network

/// Where a download may come from: GitHub, and the hosts GitHub sends release files from.
const HOSTS: [&str; 4] = [
    "raw.githubusercontent.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

fn http_get(url: &str, limit: u64, out: &mut dyn Write) -> Result<(), String> {
    let mut current = url::Url::parse(url).map_err(|_| "the address cannot be used".to_owned())?;
    // A small program on a slow connection still needs longer than the list does.
    let seconds = if url == LIST_URL { 20 } else { 30 * 60 };
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(seconds))
        .redirects(0)
        .build();
    let purpose = if url == LIST_URL {
        "fetch the list of community modules"
    } else {
        "download a module you chose to install"
    };
    for _ in 0..6 {
        let allowed = current.scheme() == "https"
            && current.port().is_none()
            && current.username().is_empty()
            && current.host_str().is_some_and(|host| HOSTS.contains(&host));
        if !allowed {
            return Err("the address is not one of GitHub's".into());
        }
        dutchman_core::activity::request(current.as_str(), purpose);
        let response = match agent
            .get(current.as_str())
            .set(
                "User-Agent",
                concat!("Dutchman/", env!("CARGO_PKG_VERSION")),
            )
            .call()
        {
            Ok(response) => response,
            Err(ureq::Error::Status(code, _)) => return Err(format!("the server answered {code}")),
            Err(ureq::Error::Transport(transport)) => {
                return Err(format!("there is no connection ({})", transport.kind()))
            }
        };
        if (300..400).contains(&response.status()) {
            let next = response
                .header("location")
                .ok_or("the server did not say where the file went")?;
            current = current
                .join(next)
                .map_err(|_| "the server sent an address that cannot be used".to_owned())?;
            continue;
        }
        let copied = std::io::copy(
            &mut response.into_reader().take(limit.saturating_add(1)),
            out,
        )
        .map_err(|error| error.to_string())?;
        if copied > limit {
            return Err("the download is larger than the list says".into());
        }
        return Ok(());
    }
    Err("the server sent us around too many times".into())
}

// ---------------------------------------------------------------------------------------------
// What is installed

/// A module program found on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub name: String,
    pub version: Option<semver::Version>,
    pub path: PathBuf,
    /// Why its version is not known, when it is not.
    pub problem: Option<String>,
    /// The extensions it reads and writes, as recorded when we installed it. `None` when the
    /// program is not ours, changed since, or the record did not keep them.
    pub reads: Option<Vec<String>>,
    pub writes: Option<Vec<String>>,
}

/// The modules in `folder`, without starting any: what we recorded when we installed one, as long
/// as the program is still that one. Of any other program only the name is known.
pub fn found_in(folder: &Path) -> Vec<Seen> {
    let records = read_records(folder);
    module_host::programs_in(folder)
        .into_iter()
        .map(|(name, path)| {
            let record = records.iter().find(|record| record.name == name);
            let hash = record.map(|_| module_package::sha256_file(&path, MAX_PROGRAM));
            let unreadable = matches!(hash, Some(Err(_)));
            let same = record.is_some_and(
                |record| matches!(&hash, Some(Ok((hash, _))) if *hash == record.sha256),
            );
            let version = record
                .filter(|_| same)
                .and_then(|record| semver::Version::parse(&record.version).ok());
            let problem = match (record, same) {
                (None, _) => Some("we did not install it, so we do not know its version"),
                (Some(_), false) if unreadable => {
                    Some("we could not check its program, so we do not know its version")
                }
                (Some(_), false) => {
                    Some("it changed since we installed it, so we do not know its version")
                }
                (Some(_), true) if version.is_none() => Some("its version was not recorded"),
                (Some(_), true) => None,
            };
            let kept = record.filter(|_| same);
            Seen {
                name,
                version,
                path,
                problem: problem.map(str::to_owned),
                reads: kept.and_then(|record| record.reads.clone()),
                writes: kept.and_then(|record| record.writes.clone()),
            }
        })
        .collect()
}

/// One listed module and how it stands on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub entry: Entry,
    pub installed: bool,
    pub installed_version: Option<semver::Version>,
    /// A newer version than the installed one is listed and can be installed here.
    pub update: bool,
    /// It can be installed on this computer: it has a download for it and a supported interface.
    pub here: bool,
}

/// An installed module the list does not know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unlisted {
    pub name: String,
    pub version: Option<semver::Version>,
    pub path: PathBuf,
    pub problem: Option<String>,
}

/// An installed module the list has withdrawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Warning {
    pub name: String,
    pub reason: String,
}

/// What `dutchman module list` shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overview {
    pub rows: Vec<Row>,
    pub unlisted: Vec<Unlisted>,
    pub warnings: Vec<Warning>,
}

/// Whether a listed module can run on this computer, and what is missing when it can't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunsHere {
    Yes,
    /// It is made for a module interface this Dutchman does not use.
    OtherInterface,
    /// It has no download for this computer.
    NoDownload,
    /// No module has a download for this kind of computer.
    UnknownComputer,
}

impl RunsHere {
    /// The word `--json` uses.
    pub fn word(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::OtherInterface => "other_interface",
            Self::NoDownload => "no_download",
            Self::UnknownComputer => "unknown_computer",
        }
    }
}

fn runs_here(entry: &Entry, platform: Option<&str>) -> RunsHere {
    if entry.interface != dutchman_core::module::INTERFACE {
        return RunsHere::OtherInterface;
    }
    match platform {
        None => RunsHere::UnknownComputer,
        Some(platform) if entry.files.contains_key(platform) => RunsHere::Yes,
        Some(_) => RunsHere::NoDownload,
    }
}

fn supported(entry: &Entry, platform: Option<&str>) -> bool {
    runs_here(entry, platform) == RunsHere::Yes
}

/// Puts the list beside what is installed.
pub fn overview(list: &List, found: &[Seen], platform: Option<&str>) -> Overview {
    let mut rows = Vec::new();
    let mut warnings = Vec::new();
    for entry in &list.entries {
        let here = supported(entry, platform);
        let installed = found.iter().find(|one| one.name == entry.name);
        let installed_version = installed.and_then(|one| one.version.clone());
        let update = entry.withdrawn.is_none()
            && here
            && installed_version
                .as_ref()
                .is_some_and(|have| *have < entry.version);
        if let (Some(_), Some(reason)) = (installed, &entry.withdrawn) {
            warnings.push(Warning {
                name: entry.name.clone(),
                reason: reason.clone(),
            });
        }
        rows.push(Row {
            entry: entry.clone(),
            installed: installed.is_some(),
            installed_version,
            update,
            here,
        });
    }
    let mut unlisted: Vec<Unlisted> = Vec::new();
    for one in found {
        let listed = list.entries.iter().any(|entry| entry.name == one.name);
        if !listed && !unlisted.iter().any(|other| other.name == one.name) {
            unlisted.push(Unlisted {
                name: one.name.clone(),
                version: one.version.clone(),
                path: one.path.clone(),
                problem: one.problem.clone(),
            });
        }
    }
    Overview {
        rows,
        unlisted,
        warnings,
    }
}

// ---------------------------------------------------------------------------------------------
// Searching the list

/// Whether `entry` matches what was typed: every word of `query` is in the name, display name,
/// author, description, or an extension it reads or writes (with or without its dot). An empty
/// query matches everything. The same rule as the search box in the desktop app.
pub fn matches(entry: &Entry, query: &str) -> bool {
    let mut hay = String::new();
    for text in [
        &entry.name,
        &entry.display_name,
        &entry.author,
        &entry.description,
    ] {
        hay.push_str(&text.to_lowercase());
        hay.push('\n');
    }
    for extension in entry.reads.iter().chain(&entry.writes) {
        hay.push_str(&format!("{extension}\n.{extension}\n"));
    }
    query
        .split_whitespace()
        .all(|word| hay.contains(&word.to_lowercase()))
}

/// Which modules `dutchman module list` shows. Everything, when nothing is set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// The words of a search, as typed.
    pub words: String,
    /// An extension the module reads, as the list writes it: lowercase, without the dot.
    pub reads: Option<String>,
    /// An extension the module writes.
    pub writes: Option<String>,
}

impl Filter {
    /// A filter from what was typed. An extension may have its dot and capital letters; one that
    /// no entry could name is an error, not an empty answer.
    pub fn new(
        words: &[String],
        reads: Option<&str>,
        writes: Option<&str>,
    ) -> Result<Self, String> {
        let one = |typed: Option<&str>, option: &str| {
            typed
                .map(|typed| {
                    let text = typed.trim();
                    let text = text.strip_prefix('.').unwrap_or(text).to_ascii_lowercase();
                    if extension_fine(&text) {
                        Ok(text)
                    } else {
                        Err(format!(
                            "\"{}\" is not a file extension. Give {option} one like step or .step.",
                            clean(typed)
                        ))
                    }
                })
                .transpose()
        };
        Ok(Self {
            words: words.join(" ").trim().to_owned(),
            reads: one(reads, "--reads")?,
            writes: one(writes, "--writes")?,
        })
    }

    /// Whether it leaves nothing out.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.reads.is_none() && self.writes.is_none()
    }

    fn keeps(&self, entry: &Entry) -> bool {
        let has =
            |want: Option<&String>, list: &[String]| want.is_none_or(|want| list.contains(want));
        matches(entry, &self.words)
            && has(self.reads.as_ref(), &entry.reads)
            && has(self.writes.as_ref(), &entry.writes)
    }

    /// For a program that is not on the list, as in the desktop app: what was typed is in its
    /// name. Its file types count only when we recorded them; it stays when they are not known.
    fn keeps_unlisted(&self, one: &Unlisted, found: &[Seen]) -> bool {
        let seen = found.iter().find(|seen| seen.name == one.name);
        let has = |want: Option<&String>, list: Option<&Vec<String>>| match (want, list) {
            (Some(want), Some(list)) => list.contains(want),
            _ => true,
        };
        one.name.contains(&self.words.to_lowercase())
            && has(
                self.reads.as_ref(),
                seen.and_then(|seen| seen.reads.as_ref()),
            )
            && has(
                self.writes.as_ref(),
                seen.and_then(|seen| seen.writes.as_ref()),
            )
    }

    /// Leaves in `view` only what matches. The warnings about withdrawn modules always stay.
    pub fn narrow(&self, view: &mut Overview, found: &[Seen]) {
        if self.is_empty() {
            return;
        }
        view.rows.retain(|row| self.keeps(&row.entry));
        view.unlisted.retain(|one| self.keeps_unlisted(one, found));
    }
}

// ---------------------------------------------------------------------------------------------
// One module

/// The installed program of one module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Have {
    pub version: Option<semver::Version>,
    pub path: PathBuf,
    /// Why its version is not known, when it is not.
    pub problem: Option<String>,
    /// Where it came from, who made it, and when we installed it, as recorded then. `None` when
    /// the program is not the one we installed, or the record did not keep it.
    pub repository: Option<String>,
    pub author: Option<String>,
    pub time: Option<String>,
}

/// What a person can do next about one module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Install,
    Update,
    /// A newer version is listed under another repository or author than the one we installed, so
    /// `update` asks about it apart.
    UpdateChanged,
    /// The listed version, or a newer one, is installed.
    Current,
    /// A program of this name is there that we did not install, or that changed since.
    Replace,
    /// The list withdrew it, and it is installed.
    Remove,
    /// The list withdrew a module of this name, and a program is there that we did not install, or
    /// that changed since.
    RemoveOther,
    /// The list withdrew it, and it is not installed.
    Withdrawn,
    OtherInterface,
    NoDownload,
    UnknownComputer,
    /// It is installed, and the list has no usable entry for it.
    NotListed,
    /// It is installed, and there is no list to look in.
    NoList,
}

impl Next {
    /// The word `--json` uses.
    pub fn word(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::UpdateChanged => "update_changed",
            Self::Current => "current",
            Self::Replace => "replace",
            Self::Remove => "remove",
            Self::RemoveOther => "remove_other",
            Self::Withdrawn => "withdrawn",
            Self::OtherInterface => "other_interface",
            Self::NoDownload => "no_download",
            Self::UnknownComputer => "unknown_computer",
            Self::NotListed => "not_listed",
            Self::NoList => "no_list",
        }
    }

    /// The command that does it, when there is one.
    pub fn command(self, name: &str) -> Option<String> {
        match self {
            Self::Install => Some(format!("dutchman module install {name}")),
            Self::Update | Self::UpdateChanged => Some(format!("dutchman module update {name}")),
            Self::Replace => Some(format!("dutchman module install {name} --force")),
            Self::Remove => Some(format!("dutchman module remove {name}")),
            Self::RemoveOther => Some(format!("dutchman module remove {name} --force")),
            Self::Current
            | Self::Withdrawn
            | Self::OtherInterface
            | Self::NoDownload
            | Self::UnknownComputer
            | Self::NotListed
            | Self::NoList => None,
        }
    }
}

/// What `dutchman module info` shows: all the list says about one module, and how it stands on
/// this computer. At least one of `entry` and `installed` is there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Details {
    pub name: String,
    pub entry: Option<Entry>,
    /// Why the list's entry for it was left out, when it was.
    pub note: Option<String>,
    /// `None` when the list has no usable entry.
    pub runs_here: Option<RunsHere>,
    pub installed: Option<Have>,
    pub next: Next,
    /// Other names on the list, or of Dutchman's own programs, that look like this one.
    pub look_alikes: Vec<String>,
}

/// What a name looks like at a glance: `widget` and `w1dget` look the same. `build-index.py`
/// refuses two such names on the list by the same rule.
fn look(name: &str) -> String {
    name.replace('-', "")
        .replace('0', "o")
        .replace(['1', 'i'], "l")
        .replace("rn", "m")
        .replace("vv", "w")
}

/// The other names on the list, and of Dutchman's own programs, that can be mistaken for `name`.
pub fn look_alikes(list: &List, name: &str) -> Vec<String> {
    let seen = look(name);
    let others: BTreeSet<&str> = list
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .chain(RESERVED)
        .filter(|other| *other != name && look(other) == seen)
        .collect();
    others.into_iter().map(str::to_owned).collect()
}

/// What to say about a module whose entry was left out: that it is there, and why we don't use it.
fn left_out_words(name: &str, note: &str) -> String {
    format!("We cannot use what the list says about {name}. {note}")
}

fn next_step(entry: Option<&Entry>, installed: Option<&Have>, here: Option<RunsHere>) -> Next {
    let (Some(entry), Some(here)) = (entry, here) else {
        return Next::NotListed;
    };
    if entry.withdrawn.is_some() {
        return match installed {
            None => Next::Withdrawn,
            // `remove` takes out only the very program we installed without `--force`.
            Some(have) if have.version.is_none() => Next::RemoveOther,
            Some(_) => Next::Remove,
        };
    }
    if installed
        .and_then(|have| have.version.as_ref())
        .is_some_and(|have| *have >= entry.version)
    {
        return Next::Current;
    }
    match here {
        RunsHere::OtherInterface => return Next::OtherInterface,
        RunsHere::NoDownload => return Next::NoDownload,
        RunsHere::UnknownComputer => return Next::UnknownComputer,
        RunsHere::Yes => {}
    }
    match installed {
        None => Next::Install,
        Some(have) if have.version.is_none() => Next::Replace,
        Some(have) => {
            let other = |old: Option<&String>, new: &str| old.is_some_and(|old| old != new);
            if other(have.repository.as_ref(), &entry.repository)
                || other(have.author.as_ref(), &entry.author)
            {
                Next::UpdateChanged
            } else {
                Next::Update
            }
        }
    }
}

/// The program of the module `name` in `folder`, and what we recorded of it. Starts nothing.
fn have(folder: &Path, name: &str) -> Option<Have> {
    let seen = found_in(folder).into_iter().find(|one| one.name == name)?;
    // `found_in` knows a version only of the very program we recorded.
    let record = seen.version.as_ref().and_then(|_| {
        read_records(folder)
            .into_iter()
            .find(|record| record.name == name)
    });
    let (repository, author, time) = record.map_or((None, None, None), |record| {
        (Some(record.repository), record.author, Some(record.time))
    });
    Some(Have {
        version: seen.version,
        path: seen.path,
        problem: seen.problem,
        repository,
        author,
        time,
    })
}

/// What this computer alone says about the module `name`, for when there is no list. `None` when
/// it is not installed.
pub fn details_without_list(name: &str, folder: Option<&Path>) -> Option<Details> {
    // The Electronics module is not one of the list's, with or without it.
    if name == "electronics" {
        return None;
    }
    Some(Details {
        name: name.to_owned(),
        entry: None,
        note: None,
        runs_here: None,
        installed: Some(have(folder?, name)?),
        next: Next::NoList,
        look_alikes: Vec::new(),
    })
}

/// Everything about the module `name`: its entry, whether it runs here, what of it is in
/// `folder`, and what to do next. Starts no program and changes nothing. An error when neither
/// the list nor the folder has it.
pub fn details(
    list: &List,
    name: &str,
    folder: Option<&Path>,
    platform: Option<&str>,
) -> Result<Details, String> {
    if name == "electronics" {
        return Err(
            "The Electronics module is not on this list. It has its own updater: use Check for update in Settings."
                .into(),
        );
    }
    if !module_host::valid_name(name) {
        return Err(format!(
            "\"{}\" is not a name a module can have. Run `dutchman module list` to see the names.",
            clean(name)
        ));
    }
    let entry = list
        .entries
        .iter()
        .find(|entry| entry.name == name)
        .cloned();
    let note = list.left_out.get(name).cloned();
    let installed = folder.and_then(|folder| have(folder, name));
    if entry.is_none() && installed.is_none() {
        return Err(match note {
            Some(note) => left_out_words(name, &note),
            None => format!(
                "\"{name}\" is not on the list, and it is not installed. Run `dutchman module list` to see what is."
            ),
        });
    }
    let runs_here = entry.as_ref().map(|entry| runs_here(entry, platform));
    let next = next_step(entry.as_ref(), installed.as_ref(), runs_here);
    Ok(Details {
        name: name.to_owned(),
        entry,
        note,
        runs_here,
        installed,
        next,
        look_alikes: look_alikes(list, name),
    })
}

// ---------------------------------------------------------------------------------------------
// The record of what we installed

/// One module we installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub version: String,
    /// The SHA-256 of the installed program.
    pub sha256: String,
    pub repository: String,
    /// Who the list said made it. `None` for a record made before this was kept.
    pub author: Option<String>,
    /// When, as `YYYY-MM-DDTHH:MM:SSZ`.
    pub time: String,
    /// The extensions the list said it reads. `None` for a record made before this was kept,
    /// when they are not known; `Some` of an empty list when it reads none.
    pub reads: Option<Vec<String>>,
    /// The extensions the list said it writes, with the same two meanings of `None` and empty.
    pub writes: Option<Vec<String>>,
}

/// The program's file name for this computer.
pub fn program_file(name: &str) -> String {
    format!("dutchman-{name}{}", std::env::consts::EXE_SUFFIX)
}

/// What we recorded in `folder`. A missing or unreadable record means nothing was recorded.
pub fn read_records(folder: &Path) -> Vec<Record> {
    let Some(bytes) = read_small(&folder.join(INSTALLED_FILE)) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    if value.get("schema").and_then(Value::as_str) != Some(INSTALLED_SCHEMA) {
        return Vec::new();
    }
    let text = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .filter(|text| text.len() <= 256 && plain(text))
            .map(str::to_owned)
    };
    value
        .get("modules")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .take(MAX_RECORDS)
                .filter_map(|item| {
                    Some(Record {
                        name: text(item, "name").filter(|name| module_host::valid_name(name))?,
                        version: text(item, "version")?,
                        sha256: text(item, "sha256")?,
                        repository: text(item, "repository")?,
                        author: text(item, "author"),
                        time: text(item, "time")?,
                        reads: item
                            .as_object()
                            .and_then(|object| extensions(object, "reads").ok()),
                        writes: item
                            .as_object()
                            .and_then(|object| extensions(object, "writes").ok()),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn write_records(folder: &Path, records: &[Record]) -> Result<(), String> {
    let modules: Vec<Value> = records
        .iter()
        .map(|record| {
            json!({
                "name": record.name,
                "version": record.version,
                "sha256": record.sha256,
                "repository": record.repository,
                "author": record.author,
                "time": record.time,
                "reads": record.reads,
                "writes": record.writes,
            })
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&json!({
        "schema": INSTALLED_SCHEMA,
        "modules": modules,
    }))
    .map_err(|error| error.to_string())?;
    text.push('\n');
    let path = folder.join(INSTALLED_FILE);
    dutchman_core::safe_output::write_own(&path, text.as_bytes())
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// The modules in `folder` that we installed and that have not changed since: a record, and a
/// regular file (not a link) whose SHA-256 is the recorded one. These are the ones `remove`
/// takes out without `force` and `prepare` replaces without it.
pub fn ours(folder: &Path) -> BTreeSet<String> {
    read_records(folder)
        .into_iter()
        .filter(|record| {
            let target = folder.join(program_file(&record.name));
            std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_file())
                && module_package::sha256_file(&target, MAX_PROGRAM)
                    .is_ok_and(|(hash, _)| hash == record.sha256)
        })
        .map(|record| record.name)
        .collect()
}

/// The unit of an age in plain words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgeUnit {
    Minute,
    Hour,
    Day,
}

/// An age in seconds as a count of whole minutes, hours, or days; `None` under a minute. The
/// command line and the app both word it from this.
pub fn age_parts(seconds: u64) -> Option<(u64, AgeUnit)> {
    if seconds < 60 {
        None
    } else if seconds < 3600 {
        Some((seconds / 60, AgeUnit::Minute))
    } else if seconds < 86_400 {
        Some((seconds / 3600, AgeUnit::Hour))
    } else {
        Some((seconds / 86_400, AgeUnit::Day))
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` for seconds since 1970.
pub fn iso_time(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let rest = seconds % 86_400;
    // Days since 1970 to a calendar date (the civil-from-days method).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

// ---------------------------------------------------------------------------------------------
// Installing

/// What an install will do, once the person has agreed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub entry: Entry,
    pub asset: Asset,
    /// The platform id the download is for.
    pub platform: String,
    /// Where the program goes.
    pub target: PathBuf,
    /// The version it replaces, when it replaces one of ours.
    pub replaces: Option<String>,
    /// It replaces a program we did not install (only with `force`).
    pub replaces_other: bool,
    /// Who stands behind the module now, when that is not who did when we installed it.
    pub changed: Option<Changed>,
    /// Other names that look like this one (see [`look_alikes`]).
    pub look_alikes: Vec<String>,
}

/// What differs between the module we installed and the one the list offers now. Each field is
/// the old value, when it differs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub repository: Option<String>,
    pub author: Option<String>,
}

/// The answer to "can I install this?"
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prepared {
    Ready(Box<Plan>),
    /// We installed this module, and this version or a newer one is already here.
    Current {
        installed: String,
        listed: String,
    },
}

/// Why this module cannot be installed, or what installing it will do. Reads the modules
/// folder; changes nothing.
pub fn prepare(
    list: &List,
    name: &str,
    folder: &Path,
    platform: Option<&str>,
    force: bool,
) -> Result<Prepared, String> {
    if name == "electronics" {
        return Err(
            "The Electronics module has its own updater: use Check for update in Settings. We do not install or remove it here."
                .into(),
        );
    }
    if !module_host::valid_name(name) {
        return Err(format!("\"{name}\" is not a name a module can have."));
    }
    let entry = list
        .entries
        .iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| match list.left_out.get(name) {
            Some(note) => left_out_words(name, note),
            None => {
                format!("\"{name}\" is not on the list. Run `dutchman module list` to see what is.")
            }
        })?;
    if let Some(reason) = &entry.withdrawn {
        return Err(format!(
            "{name} was withdrawn from the list, so we will not install it. Reason given: {reason}"
        ));
    }
    if entry.interface != dutchman_core::module::INTERFACE {
        return Err(format!(
            "{name} is made for module interface {}, and this Dutchman uses interface {}. It needs a different version of Dutchman.",
            entry.interface,
            dutchman_core::module::INTERFACE
        ));
    }
    let platform = platform.ok_or("There is no module download for this computer yet.")?;
    let asset = entry.files.get(platform).ok_or_else(|| {
        format!("{name} has no download for this computer ({platform}). It is not supported yet.")
    })?;
    let target = folder.join(program_file(name));
    let mut replaces = None;
    let mut replaces_other = false;
    let mut changed = None;
    match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "{} is a link, and we never write through a link. Remove it yourself first.",
                target.display()
            ));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(format!("{} is not a file.", target.display()));
        }
        Ok(_) => {
            let ours = read_records(folder)
                .into_iter()
                .find(|record| record.name == name)
                .filter(|record| {
                    module_package::sha256_file(&target, MAX_PROGRAM)
                        .is_ok_and(|(hash, _)| hash == record.sha256)
                });
            match ours {
                Some(record) => {
                    let have = semver::Version::parse(&record.version).ok();
                    if !force && have.is_some_and(|have| entry.version <= have) {
                        return Ok(Prepared::Current {
                            installed: record.version,
                            listed: entry.version.to_string(),
                        });
                    }
                    // An author we did not record is not known to have changed.
                    let repository =
                        (record.repository != entry.repository).then(|| record.repository.clone());
                    let author = record
                        .author
                        .clone()
                        .filter(|author| *author != entry.author);
                    if repository.is_some() || author.is_some() {
                        changed = Some(Changed { repository, author });
                    }
                    replaces = Some(record.version);
                }
                None if force => replaces_other = true,
                None => {
                    return Err(format!(
                        "A module named {name} is already installed, and we did not install it (or it has changed since we did). We left it alone. To replace it anyway, run the command again with --force."
                    ));
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{}: {error}", target.display())),
    }
    Ok(Prepared::Ready(Box::new(Plan {
        entry: entry.clone(),
        asset: asset.clone(),
        platform: platform.to_owned(),
        target,
        replaces,
        replaces_other,
        changed,
        look_alikes: look_alikes(list, &entry.name),
    })))
}

/// What `dutchman module update` will try, from the list and what is installed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdatePlan {
    /// Modules we installed, unchanged since, with a newer version listed.
    pub ready: Vec<Plan>,
    /// Installed modules the list has withdrawn, and why. Never updated.
    pub withdrawn: Vec<Warning>,
    /// A module that cannot be updated, and why.
    pub problems: Vec<Warning>,
    /// Modules we installed whose entry was left out of the list, and why, when nothing was
    /// named: whether there is a newer version is not known.
    pub left_out: Vec<Warning>,
}

/// Which modules to update: the `names`, or, when there are none, every installed module that
/// has a newer version listed. Reads the modules folder; changes nothing. A program we did not
/// install, or that changed since, is left alone.
pub fn plan_update(
    list: &List,
    names: &[String],
    folder: &Path,
    platform: Option<&str>,
) -> UpdatePlan {
    let found = found_in(folder);
    let asked = !names.is_empty();
    let wanted: Vec<String> = if asked {
        let mut seen = BTreeSet::new();
        names
            .iter()
            .filter(|name| seen.insert((*name).clone()))
            .cloned()
            .collect()
    } else {
        found.iter().map(|one| one.name.clone()).collect()
    };
    let mut plan = UpdatePlan::default();
    for name in wanted {
        let shown = clean(&name);
        let problem = |plan: &mut UpdatePlan, reason: String| {
            plan.problems.push(Warning {
                name: shown.clone(),
                reason,
            });
        };
        if name == "electronics" {
            if asked {
                problem(
                    &mut plan,
                    "The Electronics module has its own updater: use Check for update in Settings."
                        .into(),
                );
            }
            continue;
        }
        let Some(seen) = found.iter().find(|one| one.name == name) else {
            if asked {
                problem(&mut plan, format!("{shown} is not installed."));
            }
            continue;
        };
        let Some(entry) = list.entries.iter().find(|entry| entry.name == name) else {
            match list.left_out.get(&name) {
                Some(note) if asked => problem(&mut plan, left_out_words(&shown, note)),
                Some(note) if seen.version.is_some() => plan.left_out.push(Warning {
                    name: name.clone(),
                    reason: note.clone(),
                }),
                None if asked => problem(&mut plan, format!("{shown} is not on the list.")),
                _ => {}
            }
            continue;
        };
        if let Some(reason) = &entry.withdrawn {
            plan.withdrawn.push(Warning {
                name: name.clone(),
                reason: reason.clone(),
            });
            continue;
        }
        let Some(have) = &seen.version else {
            if asked {
                let why = seen
                    .problem
                    .as_deref()
                    .unwrap_or("its version is not known");
                problem(
                    &mut plan,
                    format!(
                        "We left {shown} alone: {why}. To replace it anyway, run `dutchman module install {shown} --force`."
                    ),
                );
            }
            continue;
        };
        let newer = *have < entry.version;
        match prepare(list, &name, folder, platform, false) {
            Ok(Prepared::Ready(ready)) => plan.ready.push(*ready),
            Ok(Prepared::Current { .. }) => {}
            // Only a module with something newer listed is worth a word when nothing was named.
            Err(why) if asked || newer => problem(&mut plan, why),
            Err(_) => {}
        }
    }
    plan
}

/// What an install did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    pub version: String,
    pub path: PathBuf,
    /// False when the program is in place but the record of it could not be saved (so removing
    /// it later needs `--force`).
    pub recorded: bool,
    /// What the program says about itself where the list says something else.
    pub differs: Differs,
}

/// Where a program's own `info` is not what the list says of it. Each field is what the program
/// says, when it differs. None of it stops an install: the record keeps what the list said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Differs {
    pub reads: Option<Vec<String>>,
    pub writes: Option<Vec<String>>,
    /// Only when the list says whether it takes an assembly.
    pub assemblies: Option<bool>,
}

impl Differs {
    fn between(entry: &Entry, info: &ModuleInfo) -> Self {
        // The order and a repeated extension mean nothing.
        let other = |listed: &[String], said: &[String]| {
            let listed: BTreeSet<&String> = listed.iter().collect();
            (listed != said.iter().collect::<BTreeSet<&String>>()).then(|| said.to_vec())
        };
        Self {
            reads: other(&entry.reads, &info.reads),
            writes: other(&entry.writes, &info.writes),
            assemblies: entry
                .assemblies
                .filter(|listed| *listed != info.assemblies)
                .map(|_| info.assemblies),
        }
    }

    /// Whether the program says just what the list says.
    pub fn is_empty(&self) -> bool {
        self.reads.is_none() && self.writes.is_none() && self.assemblies.is_none()
    }
}

/// The names of our temporary folder and file in the modules folder.
const DOWNLOAD_PREFIX: &str = ".dutchman-download-";
const PROGRAM_PREFIX: &str = ".dutchman-module-";

#[derive(Clone, Copy)]
enum Packing {
    Plain,
    Zip,
    TarGz,
}

fn packing(url: &str) -> Packing {
    let file = url.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    if file.ends_with(".zip") {
        Packing::Zip
    } else if file.ends_with(".tar.gz") || file.ends_with(".tgz") {
        Packing::TarGz
    } else {
        Packing::Plain
    }
}

fn archive_words(error: &ArchiveError) -> String {
    match error {
        ArchiveError::ExtraEntries | ArchiveError::ProgramMissing => format!(
            "The download must hold exactly one program with the module's own name, and nothing else ({error})."
        ),
        _ => format!("The download could not be unpacked: {error}."),
    }
}

/// Downloads the module in `plan`, checks it, and puts it in place. The download is checked for
/// its size and SHA-256 before anything is unpacked or run; the program is asked for its `info`
/// once and must match the list; then it replaces the old file in one step. If anything fails,
/// the old file stays as it was.
pub fn install(world: &dyn World, plan: &Plan, folder: &Path) -> Result<Installed, String> {
    let name = &plan.entry.name;
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("Your modules folder could not be made: {error}"))?;
    sweep(folder);
    let stage = tempfile::Builder::new()
        .prefix(DOWNLOAD_PREFIX)
        .tempdir_in(folder)
        .map_err(|error| format!("The download could not be prepared: {error}"))?;
    let mut file = tempfile::NamedTempFile::new_in(stage.path())
        .map_err(|error| format!("The download could not be prepared: {error}"))?;
    let got = world.get(&plan.asset.url, plan.asset.size, &mut file);
    // Closed here, so that it can be opened again on Windows.
    let download = file.into_temp_path();
    got.map_err(|why| format!("The download failed: {why}."))?;

    // Checked before anything is unpacked or run.
    let (hash, length) = module_package::sha256_file(&download, plan.asset.size)
        .map_err(|why| format!("The download does not match the list: {why}."))?;
    if length != plan.asset.size {
        return Err(format!(
            "The download is {length} bytes and the list says {}. We stopped before opening it.",
            plan.asset.size
        ));
    }
    if hash != plan.asset.sha256 {
        return Err(
            "The download's checksum (SHA-256) does not match the list. We stopped before opening it."
                .into(),
        );
    }

    let bytes = match packing(&plan.asset.url) {
        Packing::Plain => std::fs::read(&download)
            .map_err(|error| format!("The download could not be read: {error}"))?,
        kind => {
            let inside = format!(
                "dutchman-{name}{}",
                if plan.platform.contains("windows") {
                    ".exe"
                } else {
                    ""
                }
            );
            module_package::extract(
                &download,
                &inside,
                matches!(kind, Packing::Zip),
                true,
                MAX_PROGRAM,
            )
            .map_err(|error| archive_words(&error))?
        }
    };
    if bytes.is_empty() {
        return Err("The program in the download is empty.".into());
    }
    let program_hash = module_package::sha256_hex(&bytes);

    let mut staged = tempfile::Builder::new()
        .prefix(PROGRAM_PREFIX)
        .suffix(std::env::consts::EXE_SUFFIX)
        .tempfile_in(folder)
        .map_err(|error| {
            format!("The module could not be prepared in your modules folder: {error}")
        })?;
    staged
        .write_all(&bytes)
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|error| format!("The module could not be written: {error}"))?;
    // Close the writable handle before running it (a running file cannot be open for writing).
    let unpacked = staged.into_temp_path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&unpacked, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("The module could not be prepared: {error}"))?;
    }
    let info = world.info(&unpacked, name).map_err(|why| {
        format!("The downloaded program did not answer `info` as a module should: {why}")
    })?;
    if info.name != *name {
        return Err(format!(
            "The downloaded program calls itself \"{}\", not \"{name}\". We did not install it.",
            clean(&info.name)
        ));
    }
    if info.version != plan.entry.version {
        return Err(format!(
            "The downloaded program is version {}, and the list says {}. We did not install it.",
            info.version, plan.entry.version
        ));
    }
    if info.interface != plan.entry.interface || info.interface != dutchman_core::module::INTERFACE
    {
        return Err(format!(
            "The downloaded program uses module interface {}, and this Dutchman uses {}. We did not install it.",
            info.interface,
            dutchman_core::module::INTERFACE
        ));
    }
    // The person may have taken a while to answer, and the download takes time too: look again.
    still_replaceable(plan, folder)?;
    let old_records = read_records(folder);
    let mut records: Vec<Record> = old_records
        .iter()
        .filter(|record| record.name != *name)
        .cloned()
        .collect();
    records.push(Record {
        name: name.clone(),
        version: plan.entry.version.to_string(),
        sha256: program_hash,
        repository: plan.entry.repository.clone(),
        author: Some(plan.entry.author.clone()),
        time: iso_time(world.now()),
        reads: Some(plan.entry.reads.clone()),
        writes: Some(plan.entry.writes.clone()),
    });
    // Replacing a program we installed: the record goes first, so a record that cannot be saved
    // leaves the old program and its true record. If the program then cannot be put in place,
    // the old record goes back.
    let replacing = plan.replaces.is_some();
    if replacing {
        write_records(folder, &records).map_err(|why| {
            format!("We could not save our record of the new version ({why}), so the old version stays.")
        })?;
    }
    if let Err(error) = unpacked.persist(&plan.target) {
        if replacing {
            let _ = write_records(folder, &old_records);
        }
        return Err(format!(
            "The module could not be put in place: {}",
            error.error
        ));
    }
    let recorded = replacing || write_records(folder, &records).is_ok();
    Ok(Installed {
        name: name.clone(),
        version: plan.entry.version.to_string(),
        path: plan.target.clone(),
        recorded,
        differs: Differs::between(&plan.entry, &info),
    })
}

/// Whether the target may still be replaced as `plan` says: it is absent, or the plan replaces a
/// program of someone else's on purpose, or it is the unchanged program we installed.
fn still_replaceable(plan: &Plan, folder: &Path) -> Result<(), String> {
    let name = &plan.entry.name;
    let meta = match std::fs::symlink_metadata(&plan.target) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", plan.target.display())),
        Ok(meta) => meta,
    };
    // A link or a folder is never replaced, whatever the plan says.
    let ours = meta.is_file()
        && (plan.replaces_other
            || read_records(folder)
                .iter()
                .find(|record| record.name == *name)
                .is_some_and(|record| {
                    module_package::sha256_file(&plan.target, MAX_PROGRAM)
                        .is_ok_and(|(hash, _)| hash == record.sha256)
                }));
    if ours {
        Ok(())
    } else {
        Err(format!(
            "The program {name} in your modules folder changed while this was going on, so we left it alone and installed nothing."
        ))
    }
}

/// How old a download folder must be before it counts as left over from a stopped install.
const LEFT_OVER: Duration = Duration::from_secs(24 * 60 * 60);

/// Removes what an install that was cut off left in the modules folder: only our own temporary
/// names, and only old ones, so an install running beside this one is not disturbed.
fn sweep(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten().take(MAX_RECORDS) {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // The type of the entry itself: a link is neither, so it is never followed or removed.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|when| when.elapsed().ok())
            .is_some_and(|age| age > LEFT_OVER);
        if !old {
            continue;
        }
        // What cannot be removed stays and is tried again next time.
        if kind.is_dir() && name.starts_with(DOWNLOAD_PREFIX) {
            let _ = std::fs::remove_dir_all(entry.path());
        } else if kind.is_file() && name.starts_with(PROGRAM_PREFIX) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Why a message of this file's is what it is, for front ends that word it themselves. The
/// command line prints the messages as they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The server could not be reached.
    NoConnection,
    /// A download is not what the list says, or the program is not what the list says.
    Mismatch,
    /// The program in the modules folder changed, so it was left alone.
    Changed,
    /// A program of that name is there and we did not install it.
    NotOurs,
}

/// The reason behind one of this file's messages, when it is one of the four above. It reads the
/// phrases the messages are made with, and a test keeps the two together.
pub fn reason(message: &str) -> Option<Reason> {
    let has = |part: &str| message.contains(part);
    if has("there is no connection") {
        Some(Reason::NoConnection)
    } else if has("has changed since we installed it") || has("changed while this was going on") {
        Some(Reason::Changed)
    } else if has("and we did not install it (or")
        || (has("We did not install ") && has("so we left it"))
    {
        Some(Reason::NotOurs)
    } else if has("does not match the list")
        || has("and the list says")
        || has("larger than the list says")
    {
        Some(Reason::Mismatch)
    } else {
        None
    }
}

/// Text from a program we did not write, made safe to print.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !hidden(*c))
        .take(MAX_NAME)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Removing

/// What a removal did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removed {
    pub name: String,
    pub path: PathBuf,
}

/// Removes a module from the modules folder. Only a program we installed, and that has not
/// changed since, is removed without `force`. Electronics, a link, and anything outside the
/// folder are never removed.
pub fn remove(name: &str, folder: &Path, force: bool) -> Result<Removed, String> {
    if name == "electronics" {
        return Err(
            "The Electronics module has its own updater, and we do not remove it here.".into(),
        );
    }
    if !module_host::valid_name(name) {
        return Err(format!("\"{name}\" is not a name a module can have."));
    }
    let target = folder.join(program_file(name));
    match std::fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "{} is a link, and we never follow a link. Remove it yourself if you want it gone.",
                target.display()
            ));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(format!(
                "{} is not a file, so we left it.",
                target.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("{name} is not in your modules folder."));
        }
        Err(error) => return Err(format!("{}: {error}", target.display())),
    }
    let records = read_records(folder);
    let recorded = records.iter().find(|record| record.name == name);
    if !force {
        match recorded {
            None => {
                return Err(format!(
                    "We did not install {name}, so we left it. To remove it anyway, run the command again with --force."
                ));
            }
            Some(record) => {
                let same = module_package::sha256_file(&target, MAX_PROGRAM)
                    .is_ok_and(|(hash, _)| hash == record.sha256);
                if !same {
                    return Err(format!(
                        "{name} has changed since we installed it, so we left it. To remove it anyway, run the command again with --force."
                    ));
                }
            }
        }
    }
    std::fs::remove_file(&target)
        .map_err(|error| format!("{} could not be removed: {error}", target.display()))?;
    if recorded.is_some() {
        let left: Vec<Record> = records
            .into_iter()
            .filter(|record| record.name != name)
            .collect();
        // The program is gone either way; a record that stays only makes the next check stricter.
        let _ = write_records(folder, &left);
    }
    Ok(Removed {
        name: name.to_owned(),
        path: target,
    })
}

#[cfg(test)]
mod tests;
