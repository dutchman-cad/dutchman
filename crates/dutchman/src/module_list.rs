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
    run_install, run_list, run_remove, run_update, InstallArgs, ListArgs, RemoveArgs, UpdateArgs,
};

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use dutchman_core::module_host::{self, ModuleInfo};
use dutchman_core::module_package::{self, ArchiveError, PLATFORMS};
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
}

/// The usable entries of a list, and a note for each one left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    pub entries: Vec<Entry>,
    pub notes: Vec<String>,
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

/// True for text with no control characters (so no terminal escape codes) and no characters that
/// reorder the text around them.
fn plain(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control()
            || matches!(
                c,
                '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
            )
    })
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
        return Err(format!("\"{key}\" holds control characters"));
    }
    Ok(text.to_owned())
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
            let fine = !text.is_empty()
                && text.len() <= MAX_EXTENSION
                && text
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')
                && !text.starts_with('.')
                && !text.ends_with('.')
                && !text.contains("..");
            if fine {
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
    Ok(Entry {
        display_name: string(object, "display_name", MAX_DISPLAY)?,
        description: string(object, "description", MAX_DESCRIPTION)?,
        author: string(object, "author", MAX_AUTHOR)?,
        reads: extensions(object, "reads")?,
        writes: extensions(object, "writes")?,
        files: files(object, &owner, &repo)?,
        name,
        repository: repository_text,
        license,
        standing,
        interface,
        version,
        withdrawn,
    })
}

/// Reads the list. The whole list is refused when it is too large or is not this schema; a faulty
/// entry alone is left out, with a note, and the rest stays. Two entries with one name are both
/// left out.
pub fn parse(bytes: &[u8]) -> Result<List, String> {
    if bytes.len() as u64 > MAX_INDEX {
        return Err("the list is larger than 4 MiB".into());
    }
    let value: Value =
        serde_json::from_slice(bytes).map_err(|_| "the list could not be read".to_owned())?;
    if value.get("schema").and_then(Value::as_str) != Some(SCHEMA) {
        return Err("the list is not in a form this Dutchman reads (wrong schema)".into());
    }
    let modules = value
        .get("modules")
        .and_then(Value::as_array)
        .ok_or("the list has no modules")?;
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
    let mut note = |notes: &mut Vec<String>, text: String| {
        if notes.len() < MAX_NOTES {
            notes.push(text);
        } else {
            omitted += 1;
        }
    };
    for (position, module) in modules.iter().enumerate() {
        let name = module.get("name").and_then(Value::as_str);
        let label = match name {
            Some(name) if name.len() <= MAX_NAME && plain(name) => name.to_owned(),
            _ => format!("entry {}", position + 1),
        };
        if name.is_some_and(|name| twice.contains(name)) {
            note(
                &mut list.notes,
                format!("{label} is listed more than once, so it was left out."),
            );
            continue;
        }
        match parse_entry(module) {
            Ok(entry) => list.entries.push(entry),
            Err(why) => note(&mut list.notes, format!("{label} was left out: {why}.")),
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
    let Ok(index) = serde_json::from_slice::<Value>(index) else {
        return;
    };
    let copy = json!({"schema": CACHE_SCHEMA, "fetched": now, "index": index});
    let Ok(bytes) = serde_json::to_vec(&copy) else {
        return;
    };
    if let Some(folder) = path.parent() {
        if std::fs::create_dir_all(folder).is_err() {
            return;
        }
    }
    // A copy that cannot be saved only means no offline use later.
    let _ = dutchman_core::safe_output::write_own(path, &bytes);
}

/// The saved copy and its age in seconds, when there is a usable one.
fn saved_copy(cache: Option<&Path>, now: u64) -> Option<(List, u64)> {
    let bytes = read_small(cache?)?;
    let copy: Value = serde_json::from_slice(&bytes).ok()?;
    if copy.get("schema").and_then(Value::as_str) != Some(CACHE_SCHEMA) {
        return None;
    }
    let fetched = copy.get("fetched").and_then(Value::as_u64)?;
    let index = serde_json::to_vec(copy.get("index")?).ok()?;
    let list = parse(&index).ok()?;
    Some((list, now.saturating_sub(fetched)))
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

fn supported(entry: &Entry, platform: Option<&str>) -> bool {
    entry.interface == dutchman_core::module::INTERFACE
        && platform.is_some_and(|platform| entry.files.contains_key(platform))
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
        .ok_or_else(|| {
            format!("\"{name}\" is not on the list. Run `dutchman module list` to see what is.")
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
            if asked {
                problem(&mut plan, format!("{shown} is not on the list."));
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
        .filter(|c| !c.is_control())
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
