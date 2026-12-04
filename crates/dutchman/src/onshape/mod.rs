//! Fetch raw Onshape responses into a private, versioned bundle. No CAD decoding happens here.
mod auth;
mod derived;
mod export;
mod http;
mod store;

use auth::Auth;
pub use auth::{BearerToken, Credentials, FetchAuth};
use http::Session;
pub use http::{FetchProgress, HttpClient, NetworkClient, Request, Response};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
pub use store::{Backend, FileBackend, Source, Store, SystemBackend, NOT_CONNECTED};

pub const SCHEMA: &str = "dutchman.onshape-fetch/1";
const MAX_RESPONSE: u64 = 64 * 1024 * 1024;
const MAX_TOTAL: usize = 512 * 1024 * 1024;
const API: &str = "/api/v17";
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Url,
    Auth,
    HostMismatch,
    Budget,
    Approval,
    YearlyLimit,
    Throttle,
    Transport,
    Response,
    Io,
    Limit,
    Privacy,
    Unsupported,
    Changed,
    Export,
    Stopped,
}
impl ErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Url => "onshape/url",
            Self::Auth => "onshape/auth",
            Self::HostMismatch => "onshape/host-mismatch",
            Self::Budget => "onshape/budget",
            Self::Approval => "onshape/approval",
            Self::YearlyLimit => "onshape/yearly-limit",
            Self::Throttle => "onshape/throttle",
            Self::Transport => "onshape/transport",
            Self::Response => "onshape/response",
            Self::Io => "onshape/io",
            Self::Limit => "onshape/limit",
            Self::Privacy => "onshape/privacy",
            Self::Unsupported => "onshape/not-supported",
            Self::Changed => "onshape/changed",
            Self::Export => "onshape/export",
            Self::Stopped => "onshape/stopped",
        }
    }
}
#[derive(Debug)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    /// The system's own reason, when there is one (an I/O error's text; std's io errors carry no paths).
    pub detail: Option<String>,
    pub calls: u32,
    /// For [`ErrorKind::Approval`]: the calls the whole fetch is estimated to need.
    pub estimate: Option<u32>,
}
impl Error {
    pub(crate) fn new(kind: ErrorKind, message: &'static str) -> Self {
        Self {
            kind,
            message: message.into(),
            detail: None,
            calls: 0,
            estimate: None,
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.detail {
            Some(detail) => write!(f, "{} ({detail}; {} API calls)", self.message, self.calls),
            None => write!(f, "{} ({} API calls)", self.message, self.calls),
        }
    }
}
impl std::error::Error for Error {}
fn io_error(cause: impl std::fmt::Display) -> Error {
    let mut error = Error::new(
        ErrorKind::Io,
        "Could not read or write the private Onshape cache or bundle; check permissions and free disk space, then retry.",
    );
    error.detail = Some(cause.to_string());
    error
}
fn response_error() -> Error {
    Error::new(
        ErrorKind::Response,
        "Onshape returned an unexpected response; check document access, update Dutchman, and retry.",
    )
}
fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn part_query(query: &str, configuration: Option<&str>, linked_document: Option<&str>) -> String {
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    if !query.is_empty() {
        for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
            params.append_pair(&key, &value);
        }
    }
    if let Some(configuration) = configuration.filter(|value| !value.is_empty()) {
        params.append_pair("configuration", configuration);
    }
    if let Some(document) = linked_document {
        params.append_pair("linkDocumentId", document);
    }
    params.finish().replace('+', "%20")
}
fn id(value: &str) -> Result<String> {
    if value.len() != 24 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::new(
            ErrorKind::Url,
            "Use an Onshape document URL with 24-character document, workspace/version, and element IDs.",
        ));
    }
    Ok(value.into())
}

pub const DEFAULT_HOST: &str = "cad.onshape.com";
pub const HOST_HELP: &str = "Use cad.onshape.com or your company's <company>.onshape.com address, optionally as an https URL.";

pub fn validate_host(input: &str) -> Result<String> {
    let fail = || Error::new(ErrorKind::Url, HOST_HELP);
    let input = input.trim();
    let text = if input.contains("://") {
        input.to_owned()
    } else {
        format!("https://{input}")
    };
    let url = url::Url::parse(&text).map_err(|_| fail())?;
    let authority = text
        .split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""))
        .unwrap_or("");
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let label = host.strip_suffix(".onshape.com").unwrap_or("");
    let accepted = (1..=63).contains(&label.len())
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-');
    if !accepted
        || url.scheme() != "https"
        || authority.contains([':', '@'])
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(fail());
    }
    Ok(host)
}

pub fn check_key_host(keys_host: &str, link_host: &str) -> Result<()> {
    if keys_host != link_host {
        let mut error = Error::new(ErrorKind::HostMismatch, "");
        error.message = format!("These API keys are for {keys_host}; this link is on {link_host}. Create API keys on {link_host} (My account > Developer) and connect with them.");
        return Err(error);
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct DocumentUrl {
    pub host: String,
    pub document: String,
    pub kind: String,
    pub version: String,
    pub element: String,
}
impl DocumentUrl {
    pub fn api_base(&self) -> String {
        format!("https://{}", self.host)
    }

    fn cache_scope(&self, cache: &Path, account: &str) -> PathBuf {
        let scope = cache.join(account);
        if self.host == "cad.onshape.com" {
            scope
        } else {
            scope.join(&self.host)
        }
    }

    pub fn parse(input: &str, version: Option<&str>) -> Result<Self> {
        let fail = || {
            Error::new(ErrorKind::Url, "This isn't an Onshape document link.\nUse https://cad.onshape.com/documents/… or your company's https://<company>.onshape.com/documents/…, with /w/<workspace>/e/<element> or /v/<version>/e/<element>.")
        };
        let url = url::Url::parse(input).map_err(|_| fail())?;
        // URL parsing normalizes explicit :443 away, so inspect the authority too.
        let authority = input
            .split_once("://")
            .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""))
            .ok_or_else(fail)?;
        let host = url.host_str().unwrap_or("").to_ascii_lowercase();
        if url.scheme() != "https"
            || validate_host(&host).is_err()
            || authority.contains([':', '@'])
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query().is_some()
        {
            return Err(fail());
        }
        let segments: Vec<_> = url
            .path()
            .trim_end_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        let ["documents", did, kind @ ("w" | "v"), vid, "e", eid] = segments.as_slice() else {
            return Err(fail());
        };
        Ok(Self {
            host,
            document: id(did)?,
            kind: if version.is_some() {
                "v".into()
            } else {
                (*kind).into()
            },
            version: id(version.unwrap_or(vid))?,
            element: id(eid)?,
        })
    }
}

#[derive(clap::Args, Clone)]
pub struct FetchOptions {
    /// HTTPS cad.onshape.com or <company>.onshape.com document link to your Part Studio or assembly.
    pub document_url: String,
    /// Bundle file (default: "<document name> - <tab name>.onshape-bundle" in the current
    /// folder, or <element-id>.onshape-bundle when no name is known).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Immutable Onshape version ID, overriding the URL's workspace/version.
    #[arg(long)]
    pub version: Option<String>,
    /// Read an OAuth bearer token from a private file (or set DUTCHMAN_ONSHAPE_BEARER_TOKEN).
    #[arg(long)]
    pub bearer_token_file: Option<PathBuf>,
    /// Maximum HTTP attempts, including metadata, polling, retries and downloads. Without it
    /// the limit grows with the document's elements and parts, up to a fixed ceiling.
    #[arg(long)]
    pub max_calls: Option<u32>,
    /// Fetch without asking when the estimate is above 50 calls. Onshape's Free plan
    /// allows 2,500 API calls a year.
    #[arg(long)]
    pub yes: bool,
    /// Print the same structured report as the MCP tool.
    #[arg(long)]
    pub json: bool,
    /// Also capture an assembly STEP (2 to 22 more API calls, depending on how long Onshape takes).
    #[arg(long)]
    pub assembly_step: bool,
}

/// Everything a fetch needs that does not come from Onshape.
struct Setup {
    source: DocumentUrl,
    credentials: FetchAuth,
    cache: PathBuf,
    output: PathBuf,
    /// No `--out`: the bundle is renamed after the design's title once it is written.
    retitle: bool,
}

fn setup(options: &FetchOptions) -> Result<Setup> {
    let source = DocumentUrl::parse(&options.document_url, options.version.as_deref())?;
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).ok_or_else(|| Error::new(ErrorKind::Io, "Set HOME or USERPROFILE so Dutchman can find its private Onshape config and cache."))?;
    let credentials = FetchAuth::find(&Store::system(), options.bearer_token_file.as_deref())?
        .ok_or_else(|| Error::new(ErrorKind::Auth, NOT_CONNECTED))?;
    let cache = dutchman_telemetry::isolated_dir("cache")
        .unwrap_or_else(|| {
            std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".cache"))
                .join("dutchman")
        })
        .join("onshape");
    let output = options.out.clone().unwrap_or_else(|| {
        PathBuf::from(format!(
            "{}{}.onshape-bundle",
            if source.host == "cad.onshape.com" {
                String::new()
            } else {
                format!("{}-", source.host)
            },
            source.element
        ))
    });
    Ok(Setup {
        source,
        credentials,
        cache,
        output,
        retitle: options.out.is_none(),
    })
}

/// The name a bundle goes by: "Document - Tab", or just the document name when the tab
/// name is missing, empty or the same. Control and path-unsafe characters are dropped,
/// whitespace collapses, and it stops at 100 characters. `None` when nothing is left.
pub fn bundle_title(document: &str, tab: Option<&str>) -> Option<String> {
    fn clean(text: &str) -> String {
        let kept: String = text
            .chars()
            .map(|c| {
                if c.is_control() || "/\\:*?\"<>|".contains(c) {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        kept.split_whitespace().collect::<Vec<_>>().join(" ")
    }
    let document = clean(document);
    let tab = clean(tab.unwrap_or_default());
    let full = match (document.is_empty(), tab.is_empty() || tab == document) {
        (true, true) => return None,
        (true, false) => tab,
        (false, true) => document,
        (false, false) => format!("{document} - {tab}"),
    };
    let capped: String = full.chars().take(100).collect();
    let title = capped.trim_end_matches(['.', ' ']).trim_start_matches('.');
    (!title.is_empty()).then(|| title.to_owned())
}

/// The document id and root element a bundle's manifest names; `None` for anything else.
pub fn bundle_design(path: &Path) -> Option<(String, String)> {
    let file = std::fs::File::open(path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let entry = zip.by_name("manifest.json").ok()?;
    let mut bytes = Vec::new();
    entry.take(MAX_RESPONSE).read_to_end(&mut bytes).ok()?;
    let manifest: Value = serde_json::from_slice(&bytes).ok()?;
    let document = manifest.pointer("/document/id")?.as_str()?.to_owned();
    let element = manifest.get("root_element")?.as_str()?.to_owned();
    Some((document, element))
}

/// Moves a finished bundle to `<title>.onshape-bundle` beside it. A bundle of the same
/// document and element already there is replaced, as a fetch again replaces the id-named
/// file; any other file is kept, and the name gets " (2)", " (3)" and so on. Returns the
/// final path. The replies the fetch cached live elsewhere, so a resumed fetch does not
/// depend on this name.
pub fn retitle(output: &Path, title: &str) -> Result<PathBuf> {
    let folder = output.parent().unwrap_or_else(|| Path::new(""));
    let design = bundle_design(output);
    let mut number = 1u32;
    loop {
        let name = if number == 1 {
            format!("{title}.onshape-bundle")
        } else {
            format!("{title} ({number}).onshape-bundle")
        };
        let target = folder.join(name);
        if target == output {
            return Ok(target);
        }
        if !target.exists() || (design.is_some() && bundle_design(&target) == design) {
            std::fs::rename(output, &target).map_err(io_error)?;
            return Ok(target);
        }
        number = number.saturating_add(1);
    }
}

/// Renames a default-named bundle after its title, and reports the final path. A failed
/// rename keeps the id-named bundle, which is complete.
fn finish(result: Result<FetchReport>, retitle_default: bool) -> Result<FetchReport> {
    result.map(|mut report| {
        if retitle_default {
            if let Some(title) = &report.title {
                if let Ok(path) = retitle(&report.output, title) {
                    if let Some(step) = &report.assembly_step {
                        let target = path.with_extension("step");
                        if target != *step {
                            match read_bounded(step, MAX_RESPONSE).and_then(|bytes| write_attachment(&target, &bytes)) {
                                Ok(()) => {
                                    let _ = std::fs::remove_file(step);
                                    report.assembly_step = Some(target);
                                }
                                Err(_) => {
                                    report.assembly_step_note = Some("The assembly STEP kept its earlier name because the new STEP name could not be saved. Use Save STEP to choose a location.".into());
                                }
                            }
                        }
                    }
                    report.output = path;
                }
            }
        }
        report
    })
}

/// Fetches, and asks nothing: the MCP tool and scripts get the same stop with the estimate
/// when the fetch is above [`ASK_ABOVE_CALLS`] and not allowed (see [`fetch_gated`]).
pub fn run(options: &FetchOptions) -> Value {
    run_with_progress(options, None)
}

/// [`run`], telling `progress` after each call.
pub fn run_with_progress(
    options: &FetchOptions,
    mut progress: Option<&mut dyn FetchProgress>,
) -> Value {
    let result = setup(options).and_then(|setup| {
        // Reborrow for this fetch alone; the caller's progress outlives it.
        let progress = progress
            .as_mut()
            .map(|progress| &mut **progress as &mut dyn FetchProgress);
        let result = fetch_gated_watched(
            &mut NetworkClient::default(),
            &setup.credentials,
            &setup.source,
            &setup.output,
            &setup.cache,
            options.max_calls,
            options.yes,
            progress,
            options.assembly_step,
        );
        let report = finish(result, setup.retitle)?;
        dutchman_core::safe_output::write_own(
            &report.output.with_extension("onshape-source-url"),
            options.document_url.as_bytes(),
        )
        .map_err(|_| {
            Error::new(
                ErrorKind::Io,
                "Could not save the source link. Fetch again to retry.",
            )
        })?;
        Ok(report)
    });
    crate::json::onshape_fetch(&result)
}

/// Estimates the calls a fetch will need, for the command line and the app to show before
/// anything is spent. Spends only the few calls that list the document.
pub fn estimate(options: &FetchOptions) -> Result<Estimate> {
    let setup = setup(options)?;
    estimate_calls(
        &mut NetworkClient::default(),
        &setup.credentials,
        &setup.source,
        &setup.cache,
    )
}

/// Fetches after the estimate was shown and, if it was above [`ASK_ABOVE_CALLS`], allowed.
pub fn run_after(options: &FetchOptions, estimate: &Estimate) -> Value {
    run_after_with_progress(options, estimate, None)
}

/// [`run_after`], telling `progress` after each call.
pub fn run_after_with_progress(
    options: &FetchOptions,
    estimate: &Estimate,
    mut progress: Option<&mut dyn FetchProgress>,
) -> Value {
    let result = setup(options).and_then(|setup| {
        let progress = progress
            .as_mut()
            .map(|progress| &mut **progress as &mut dyn FetchProgress);
        let result = fetch_auth(
            &mut NetworkClient::default(),
            setup.credentials.as_auth(),
            &setup.source,
            &setup.output,
            &setup.cache,
            http::AUTO_BASE_CALLS.max(
                estimate
                    .calls
                    .saturating_add(if options.assembly_step { 3 } else { 0 })
                    .min(http::AUTO_CEILING_CALLS),
            ),
            true,
            Some(estimate),
            progress,
            options.assembly_step,
        );
        finish(result, setup.retitle)
    });
    crate::json::onshape_fetch(&result)
}

/// A fetch above this many estimated calls needs the user's go. Onshape's Free and Standard
/// plans allow 2,500 API calls a year, so a large fetch is a real share of it.
pub const ASK_ABOVE_CALLS: u32 = 50;
/// Calls a year on Onshape's Free plan, named wherever Dutchman asks.
pub const FREE_PLAN_YEARLY_CALLS: u32 = 2500;

/// A call count with a thousands separator from 1,000 up: 2500 reads "2,500".
pub fn calls_text(calls: u32) -> String {
    let digits = calls.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// What a fetch is expected to cost, worked out from the document's own listing.
#[derive(Debug, Clone)]
pub struct Estimate {
    /// Calls the whole fetch is expected to use, including estimate-time listings. An
    /// estimate: body contents and some referenced studios can only be known once fetched.
    pub calls: u32,
    /// Real requests the estimate itself made. Cached replies are not counted.
    pub listing_calls: u32,
    /// Part Studios and assemblies the fetch is expected to read.
    pub elements: u32,
    mid: String,
    /// Whether reference discovery completed before the approval boundary.
    discovery_complete: bool,
}
impl Estimate {
    pub fn needs_approval(&self) -> bool {
        !self.discovery_complete || self.calls > ASK_ABOVE_CALLS
    }

    /// The text that asks for the user's go, without naming a command-line option.
    pub fn question(&self) -> String {
        let estimate = if self.discovery_complete {
            format!("about {}", calls_text(self.calls))
        } else {
            format!("at least {}", calls_text(self.calls))
        };
        format!(
            "This document needs {estimate} of your yearly Onshape API calls ({} on Free plans). Continue?",
            calls_text(FREE_PLAN_YEARLY_CALLS)
        )
    }

    /// The stop for a fetch that needs a go it did not get.
    pub fn approval_error(&self) -> Error {
        let mut error = Error::new(ErrorKind::Approval, APPROVAL_NEEDED);
        error.calls = self.listing_calls;
        error.estimate = Some(self.calls);
        error
    }
}

pub const APPROVAL_NEEDED: &str = "This Onshape document needs more of your yearly API calls than Dutchman spends without asking (Onshape's Free plan allows 2,500 a year), so it stopped before fetching. Ask the user, then allow it with --yes on the command line, or with an explicit --max-calls (MCP: max_calls) that caps the calls it may use.";
/// What a stop at the call limit says on the command line: the calls spent, what the whole
/// document needs, and the `--max-calls` that finishes it. Cached replies cost none on the
/// rerun.
pub fn budget_stop_text(calls: u32, estimate: Option<u32>) -> String {
    let spent = calls_text(calls);
    match estimate {
        Some(needed) => {
            // A limit that does not exceed the calls already spent would stop at once.
            let needed = needed.max(calls.saturating_add(1));
            format!(
                "Onshape call budget reached after {spent} API calls; this document needs about {}. Rerun with --max-calls {needed} (MCP: max_calls) to finish; replies already fetched cost no calls.",
                calls_text(needed)
            )
        }
        None => format!(
            "Onshape call budget reached after {spent} API calls. Rerun with a larger --max-calls (MCP: max_calls) to finish; replies already fetched cost no calls."
        ),
    }
}
pub const APPROVAL_DECLINED: &str = "Fetch canceled. No more Onshape API calls were used.";

/// Lists the document and counts what the fetch will read. For assemblies, this also reads
/// reachable assembly definitions and the feature lists of external Part Studios.
pub fn estimate_calls<C: HttpClient>(
    client: &mut C,
    credentials: &FetchAuth,
    source: &DocumentUrl,
    cache: &Path,
) -> Result<Estimate> {
    estimate_calls_with_limit(client, credentials, source, cache, ASK_ABOVE_CALLS)
}

fn estimate_calls_with_limit<C: HttpClient>(
    client: &mut C,
    credentials: &FetchAuth,
    source: &DocumentUrl,
    cache: &Path,
    listing_limit: u32,
) -> Result<Estimate> {
    let credentials = credentials.as_auth();
    check_source(&credentials, source)?;
    let mut session = Session {
        assembly_step: false,
        origin: source.api_base(),
        client,
        credentials,
        calls: 0,
        max_calls: listing_limit,
        auto: false,
        progress: None,
        needed: None,
    };
    let (scope, mid) = resolve(&mut session, source, cache)?;
    let mut discovered_elements = 0usize;
    let result = (|| {
        let content_kind = if source.kind == "v" { "v" } else { "m" };
        let content_id = if source.kind == "v" {
            source.version.clone()
        } else {
            mid.clone()
        };
        let mut fetcher = Fetcher::new(&mut session, &scope, source, &mid, content_kind);
        document_name(&mut fetcher, source)?;
        let tabs = fetcher.json(
            &format!(
                "{API}/documents/d/{}/{content_kind}/{content_id}/elements",
                source.document
            ),
            "",
        )?;
        let tabs = tabs.as_array().ok_or_else(response_error)?;
        let kind_of = |tab: &Value| {
            tab.get("elementType")
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let linked = tabs
            .iter()
            .find(|tab| tab.get("id").and_then(Value::as_str) == Some(&source.element))
            .ok_or_else(response_error)?;
        let studios = |tabs: &[Value]| {
            tabs.iter()
                .filter(|tab| matches!(kind_of(tab).as_deref(), Some("PARTSTUDIO" | "ASSEMBLY")))
                .count()
        };
        // An assembly may use any studio of the document; a studio is read alone.
        let mut elements = if kind_of(linked).as_deref() == Some("ASSEMBLY") {
            studios(tabs)
        } else {
            1
        };
        discovered_elements = elements;
        let mut remaining = u32::try_from(elements)
            .unwrap_or(u32::MAX)
            .saturating_mul(http::AUTO_ELEMENT_CALLS);
        for tab in tabs {
            let Some(element) = tab.get("id").and_then(Value::as_str) else {
                continue;
            };
            if kind_of(linked).as_deref() != Some("ASSEMBLY") && element != source.element {
                continue;
            }
            match kind_of(tab).as_deref() {
                Some("ASSEMBLY") => {
                    let base = format!(
                        "{API}/assemblies/d/{}/{content_kind}/{content_id}/e/{element}/features",
                        source.document
                    );
                    if fetcher.is_cached(&base, "") {
                        remaining = remaining.saturating_sub(http::AUTO_ELEMENT_CALLS);
                    }
                }
                Some("PARTSTUDIO") => {
                    if let Some(missing) = cached_partstudio_missing(
                        &mut fetcher,
                        source,
                        element,
                        content_kind,
                        &content_id,
                    )? {
                        remaining = remaining
                            .saturating_sub(http::AUTO_ELEMENT_CALLS)
                            .saturating_add(missing);
                    }
                }
                _ => {}
            }
        }
        if kind_of(linked).as_deref() == Some("ASSEMBLY") {
            let mut queue = VecDeque::from([source.element.clone()]);
            let mut visited = BTreeSet::new();
            let mut external = BTreeSet::new();
            while let Some(element) = queue.pop_front() {
                if !visited.insert(element.clone()) {
                    continue;
                }
                if visited.len() > 1000 {
                    return Err(Error::new(
                        ErrorKind::Limit,
                        "The Onshape assembly references too many assemblies to estimate; choose a smaller assembly.",
                    ));
                }
                let Some(tab) = tabs
                    .iter()
                    .find(|tab| tab.get("id").and_then(Value::as_str) == Some(&element))
                else {
                    return Err(response_error());
                };
                if kind_of(tab).as_deref() != Some("ASSEMBLY") {
                    continue;
                }
                let definition_path = format!(
                    "{API}/assemblies/d/{}/{content_kind}/{content_id}/e/{element}",
                    source.document
                );
                let definition = fetcher.json(
                    &definition_path,
                    "includeMateFeatures=true&includeMateConnectors=true",
                )?;
                references(
                    &definition,
                    &source.document,
                    &mid,
                    &mut queue,
                    &mut external,
                )?;
            }
            let mut estimated = BTreeSet::new();
            let mut ancestry =
                BTreeSet::from([(source.document.clone(), mid.clone(), source.element.clone())]);
            for (
                document,
                element,
                external_version,
                external_mid,
                configuration,
                linked_document,
            ) in external
            {
                let identity = (document.clone(), external_version.clone(), element.clone());
                ancestry.insert(identity.clone());
                remaining = remaining.saturating_add(estimate_external_partstudio(
                    fetcher.session,
                    &scope,
                    &source.host,
                    &document,
                    &external_version,
                    &element,
                    &external_mid,
                    configuration.as_deref(),
                    linked_document.as_deref(),
                    &ancestry,
                    &mut estimated,
                    &mut elements,
                )?);
                discovered_elements = elements;
                ancestry.remove(&identity);
            }
        }
        let listing_calls = session.calls;
        Ok(Estimate {
            calls: listing_calls.saturating_add(remaining),
            listing_calls,
            elements: u32::try_from(elements).unwrap_or(u32::MAX),
            mid: mid.clone(),
            discovery_complete: true,
        })
    })();
    match result {
        Err(error)
            if listing_limit == ASK_ABOVE_CALLS
                && error.kind == ErrorKind::Budget
                && session.calls >= listing_limit =>
        {
            Ok(Estimate {
                calls: ASK_ABOVE_CALLS.saturating_add(1),
                listing_calls: session.calls,
                elements: u32::try_from(discovered_elements).unwrap_or(u32::MAX),
                mid,
                discovery_complete: false,
            })
        }
        result => result,
    }
}

/// Replaces the conservative reservation when a local Part Studio's feature history is
/// already cached, counting the remaining reads using the same rules as capture.
fn cached_partstudio_missing<C: HttpClient>(
    fetcher: &mut Fetcher<'_, '_, C>,
    source: &DocumentUrl,
    element: &str,
    content_kind: &str,
    content_id: &str,
) -> Result<Option<u32>> {
    let base = format!(
        "{API}/partstudios/d/{}/{content_kind}/{content_id}/e/{element}",
        source.document
    );
    let features_path = format!("{base}/features");
    let features_query = "rollbackBarIndex=-1&includeGeometryIds=true&noSketchGeometry=false";
    if !fetcher.is_cached(&features_path, features_query) {
        return Ok(None);
    }
    let features = fetcher.json(&features_path, features_query)?;
    let list = features
        .get("features")
        .and_then(Value::as_array)
        .ok_or_else(response_error)?;
    if list.len() > 10000 {
        return Err(Error::new(
            ErrorKind::Limit,
            "The Onshape Part Studio has too many features to estimate; fetch a smaller element.",
        ));
    }
    let mut wanted = BTreeSet::new();
    for (index, feature) in list.iter().enumerate() {
        if feature.get("suppressed").and_then(Value::as_bool) != Some(true)
            && needs_topology(feature, 0)?
        {
            wanted.insert(index);
        }
    }
    for index in part_creators(list) {
        wanted.insert(index);
        wanted.insert(index.saturating_add(1));
    }
    let mut missing = wanted
        .iter()
        .map(|index| {
            fetcher.missing(
                &format!("{base}/bodydetails"),
                &bodydetails_query(*index, list.len()),
            )
        })
        .sum::<u32>();
    let configuration = format!(
        "{API}/elements/d/{}/{content_kind}/{content_id}/e/{element}/configuration",
        source.document
    );
    let variables = format!(
        "{API}/variables/d/{}/{content_kind}/{content_id}/e/{element}/variables",
        source.document
    );
    missing = missing
        .saturating_add(fetcher.missing(&configuration, ""))
        .saturating_add(fetcher.missing(&variables, "includeValuesAndReferencedVariables=true"))
        .saturating_add(fetcher.missing(&format!("{base}/sketches"), ""));
    if !sketch_only(list) {
        missing = missing.saturating_add(fetcher.step_calls_missing(source, element, None, None)?);
    }
    if source.kind == "w" && element == source.element {
        missing = missing.saturating_add(1);
    }
    Ok(Some(missing))
}

/// Estimates the uncached calls for a referenced Part Studio without fetching its body
/// details or STEP export. Its document name, element listing, and feature list are read as
/// part of the estimate so the remaining work can be counted from the actual feature history.
#[allow(clippy::too_many_arguments)]
fn estimate_external_partstudio<C: HttpClient>(
    session: &mut Session<'_, C>,
    scope: &Path,
    host: &str,
    document: &str,
    version: &str,
    element: &str,
    mid: &str,
    configuration: Option<&str>,
    linked_document: Option<&str>,
    ancestry: &BTreeSet<(String, String, String)>,
    estimated: &mut BTreeSet<(String, String, String, String)>,
    elements: &mut usize,
) -> Result<u32> {
    let identity = (
        document.to_owned(),
        version.to_owned(),
        element.to_owned(),
        configuration.unwrap_or_default().to_owned(),
    );
    if !estimated.insert(identity) {
        return Ok(0);
    }
    *elements = (*elements).saturating_add(1);
    let source = DocumentUrl {
        host: host.to_owned(),
        document: document.to_owned(),
        kind: "v".into(),
        version: version.to_owned(),
        element: element.to_owned(),
    };
    let mut fetcher = Fetcher::new(session, scope, &source, mid, "v");
    document_name(&mut fetcher, &source)?;
    let tabs_path = format!("{API}/documents/d/{document}/v/{version}/elements");
    let tabs = fetcher.json(&tabs_path, "")?;
    let tabs = tabs.as_array().ok_or_else(response_error)?;
    if tabs.len() > 10000 {
        return Err(Error::new(
            ErrorKind::Limit,
            "The Onshape document has too many tabs to estimate; fetch a smaller element.",
        ));
    }
    let tab = tabs
        .iter()
        .find(|tab| tab.get("id").and_then(Value::as_str) == Some(element))
        .ok_or_else(response_error)?;
    if tab.get("elementType").and_then(Value::as_str) != Some("PARTSTUDIO") {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "Only external Part Studio references are supported; fetch an assembly without external assemblies.",
        ));
    }
    let base = format!("{API}/partstudios/d/{document}/v/{version}/e/{element}");
    let features_path = format!("{base}/features");
    let features_query = part_query(
        "rollbackBarIndex=-1&includeGeometryIds=true&noSketchGeometry=false",
        configuration,
        linked_document,
    );
    let features = fetcher.json(&features_path, &features_query)?;
    let list = features
        .get("features")
        .and_then(Value::as_array)
        .ok_or_else(response_error)?;
    if list.len() > 10000 {
        return Err(Error::new(
            ErrorKind::Limit,
            "The Onshape Part Studio has too many features to estimate; fetch a smaller element.",
        ));
    }

    let mut wanted = BTreeSet::new();
    for (index, feature) in list.iter().enumerate() {
        if feature.get("suppressed").and_then(Value::as_bool) != Some(true)
            && needs_topology(feature, 0)?
        {
            wanted.insert(index);
        }
    }
    for index in part_creators(list) {
        wanted.insert(index);
        wanted.insert(index.saturating_add(1));
    }
    if ancestry.len() > 1 {
        wanted.insert(list.len());
    }

    let mut remaining = 0u32;
    for index in wanted {
        remaining = remaining.saturating_add(fetcher.missing(
            &format!("{base}/bodydetails"),
            &part_query(
                &bodydetails_query(index, list.len()),
                configuration,
                linked_document,
            ),
        ));
    }
    let configuration_path =
        format!("{API}/elements/d/{document}/v/{version}/e/{element}/configuration");
    let variables_path = format!("{API}/variables/d/{document}/v/{version}/e/{element}/variables");
    remaining = remaining
        .saturating_add(fetcher.missing(
            &configuration_path,
            &part_query("", configuration, linked_document),
        ))
        .saturating_add(fetcher.missing(
            &variables_path,
            &part_query(
                "includeValuesAndReferencedVariables=true",
                configuration,
                linked_document,
            ),
        ))
        .saturating_add(fetcher.missing(
            &format!("{base}/sketches"),
            &part_query("", configuration, linked_document),
        ));
    if !sketch_only(list) {
        remaining = remaining.saturating_add(fetcher.step_calls_missing(
            &source,
            element,
            configuration,
            linked_document,
        )?);
    }

    let derived = collect_derived_references(list)?;
    drop(fetcher);
    for (derived_document, derived_version, derived_element) in derived {
        let identity = (
            derived_document.clone(),
            derived_version.clone(),
            derived_element.clone(),
        );
        if ancestry.contains(&identity) {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "Derived Part Studios repeat a reference; fetch a Part Studio without a reference cycle.",
            ));
        }
        let resolution = scope.join(format!(
            "{}-v-{}-resolution.json",
            derived_document, derived_version
        ));
        let derived_mid = if resolution.exists() {
            String::from_utf8(read_bounded(&resolution, 128)?).map_err(|_| response_error())?
        } else {
            let derived_source = DocumentUrl {
                host: host.to_owned(),
                document: derived_document.clone(),
                kind: "v".into(),
                version: derived_version.clone(),
                element: derived_element.clone(),
            };
            let current = current_microversion(session, &derived_source)?;
            private_write(&resolution, current.as_bytes())?;
            current
        };
        let mut next_ancestry = ancestry.clone();
        next_ancestry.insert(identity);
        remaining = remaining.saturating_add(estimate_external_partstudio(
            session,
            scope,
            host,
            &derived_document,
            &derived_version,
            &derived_element,
            &derived_mid,
            None,
            None,
            &next_ancestry,
            estimated,
            elements,
        )?);
    }
    Ok(remaining)
}

fn collect_derived_references(features: &[Value]) -> Result<BTreeSet<(String, String, String)>> {
    fn collect(
        value: &Value,
        depth: usize,
        found: &mut BTreeSet<(String, String, String)>,
    ) -> Result<()> {
        if depth > 64 {
            return Err(response_error());
        }
        if let (Some(document), Some(version), Some(element)) = (
            value.get("documentId").and_then(Value::as_str),
            value.get("versionId").and_then(Value::as_str),
            value.get("elementId").and_then(Value::as_str),
        ) {
            found.insert((id(document)?, id(version)?, id(element)?));
            if found.len() > 1000 {
                return Err(response_error());
            }
        }
        match value {
            Value::Object(object) => {
                for child in object.values() {
                    collect(child, depth + 1, found)?;
                }
            }
            Value::Array(array) if array.len() <= 10_000 => {
                for child in array {
                    collect(child, depth + 1, found)?;
                }
            }
            Value::Array(_) => return Err(response_error()),
            _ => {}
        }
        Ok(())
    }

    let mut found = BTreeSet::new();
    for feature in features {
        if feature.get("suppressed").and_then(Value::as_bool) == Some(true)
            || feature.get("parentSuppressed").and_then(Value::as_bool) == Some(true)
            || !matches!(
                feature.get("featureType").and_then(Value::as_str),
                Some("derived" | "importDerived")
            )
        {
            continue;
        }
        collect(feature, 0, &mut found)?;
    }
    Ok(found)
}

/// Fetches once the estimate was shown and any needed go was given. The call limit is the
/// automatic one, and the calls the estimate made count against it.
pub fn fetch_approved<C: HttpClient>(
    client: &mut C,
    credentials: &FetchAuth,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    estimate: &Estimate,
) -> Result<FetchReport> {
    fetch_approved_watched(client, credentials, source, output, cache, estimate, None)
}

/// [`fetch_approved`], telling `progress` after each call.
pub fn fetch_approved_watched<'a, C: HttpClient>(
    client: &'a mut C,
    credentials: &'a FetchAuth,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    estimate: &Estimate,
    progress: Option<&'a mut dyn FetchProgress>,
) -> Result<FetchReport> {
    fetch_auth(
        client,
        credentials.as_auth(),
        source,
        output,
        cache,
        // The limit fits the estimate the user was shown, so a document that needs a call
        // more than the starting limit is not stopped at it. It still grows as work is found.
        http::AUTO_BASE_CALLS
            .max(estimate.listing_calls)
            .max(estimate.calls.min(http::AUTO_CEILING_CALLS)),
        true,
        Some(estimate),
        progress,
        false,
    )
}

/// What a command line decides about an estimate. `answer` is asked only when `interactive`
/// and the estimate is above [`ASK_ABOVE_CALLS`] without `yes`.
pub fn approval(
    estimate: &Estimate,
    yes: bool,
    interactive: bool,
    answer: impl FnOnce(&Estimate) -> bool,
) -> Result<()> {
    if !estimate.needs_approval() || yes {
        return Ok(());
    }
    if !interactive {
        return Err(estimate.approval_error());
    }
    if answer(estimate) {
        Ok(())
    } else {
        let mut error = estimate.approval_error();
        error.message = APPROVAL_DECLINED.into();
        Err(error)
    }
}

/// The whole gated fetch. An explicit `max_calls` is the user's own ceiling and the consent
/// to spend up to it, so nothing is estimated or asked. Otherwise the document is estimated
/// first; above [`ASK_ABOVE_CALLS`] and without `yes` it stops with the estimate and spends
/// no more than the listing.
pub fn fetch_gated<C: HttpClient>(
    client: &mut C,
    credentials: &FetchAuth,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    max_calls: Option<u32>,
    yes: bool,
) -> Result<FetchReport> {
    fetch_gated_watched(
        client,
        credentials,
        source,
        output,
        cache,
        max_calls,
        yes,
        None,
        false,
    )
}

/// [`fetch_gated`], telling `progress` after each call.
#[allow(clippy::too_many_arguments)]
fn fetch_gated_watched<'a, C: HttpClient>(
    client: &'a mut C,
    credentials: &'a FetchAuth,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    max_calls: Option<u32>,
    yes: bool,
    progress: Option<&'a mut dyn FetchProgress>,
    assembly_step: bool,
) -> Result<FetchReport> {
    if let Some(limit) = max_calls {
        return fetch_auth(
            client,
            credentials.as_auth(),
            source,
            output,
            cache,
            limit,
            false,
            None,
            progress,
            assembly_step,
        );
    }
    let estimate = estimate_calls(client, credentials, source, cache)?;
    approval(&estimate, yes, false, |_| false)?;
    fetch_auth(
        client,
        credentials.as_auth(),
        source,
        output,
        cache,
        http::AUTO_BASE_CALLS.max(
            estimate
                .calls
                .saturating_add(if assembly_step { 3 } else { 0 })
                .min(http::AUTO_CEILING_CALLS),
        ),
        true,
        Some(&estimate),
        progress,
        assembly_step,
    )
}

/// The name of the account the keys belong to, from one cheap authenticated call. Nothing
/// else about the account is read or kept.
pub fn session_user<C: HttpClient>(client: &mut C, credentials: &Credentials) -> Result<String> {
    let mut session = Session {
        assembly_step: false,
        origin: format!("https://{}", credentials.host()),
        client,
        credentials: Auth::ApiKeys(credentials),
        calls: 0,
        max_calls: 1,
        auto: false,
        progress: None,
        needed: None,
    };
    let response = session
        .request("GET", &format!("{API}/users/sessioninfo"), "", b"")
        .map_err(|mut error| {
            if error.kind == ErrorKind::Auth {
                error.message = "Onshape did not accept these keys; copy both in full from Onshape's developer portal, with the read profile and read documents permissions, and retry.".into();
            }
            error
        })?;
    if !(200..300).contains(&response.status) {
        return Err(Error::new(
            ErrorKind::Response,
            "Onshape could not check the keys right now; retry in a moment.",
        ));
    }
    let value: Value = serde_json::from_slice(&response.body).map_err(|_| response_error())?;
    Ok(value
        .get("name")
        .and_then(Value::as_str)
        .map(|name| {
            name.chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect::<String>()
        })
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "your Onshape account".into()))
}

/// What `status` found.
#[derive(Debug)]
pub enum Connection {
    NotConnected,
    Connected {
        user: String,
        source: Source,
        host: String,
    },
    /// Keys are saved, but Onshape could not confirm them now.
    Unchecked {
        source: Source,
        host: String,
        error: Error,
    },
}

/// Looks for saved keys and, when there are some, asks Onshape who they belong to.
pub fn status<C: HttpClient>(store: &Store, client: &mut C) -> Result<Connection> {
    let Some((credentials, source)) = store.find()? else {
        return Ok(Connection::NotConnected);
    };
    Ok(match session_user(client, &credentials) {
        Ok(user) => Connection::Connected {
            user,
            source,
            host: credentials.host().into(),
        },
        Err(error) => Connection::Unchecked {
            source,
            error,
            host: credentials.host().into(),
        },
    })
}

/// Checks the keys with Onshape, and only then saves them. Returns the account name and where
/// they were saved. Wrong keys are never stored.
pub fn login<C: HttpClient>(
    store: &Store,
    client: &mut C,
    access: String,
    secret: String,
    host: Option<&str>,
) -> Result<(String, Source)> {
    let credentials = Credentials::new(access, secret)?.with_host(host)?;
    let user = session_user(client, &credentials)?;
    let source = store.save(&credentials)?;
    Ok((user, source))
}

pub struct FetchReport {
    pub assembly_step_note: Option<String>,
    /// Sidecar written by this fetch, if any.
    pub assembly_step: Option<PathBuf>,
    pub output: PathBuf,
    /// The design's title ([`bundle_title`]), when the document and tab names give one.
    pub title: Option<String>,
    pub microversion: String,
    pub calls: u32,
    pub cache_hits: u32,
}

pub fn fetch<C: HttpClient>(
    client: &mut C,
    credentials: &Credentials,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    max_calls: u32,
) -> Result<FetchReport> {
    fetch_auth(
        client,
        Auth::ApiKeys(credentials),
        source,
        output,
        cache,
        max_calls,
        false,
        None,
        None,
        false,
    )
}

/// Fetch using either API keys or an OAuth bearer token.
pub fn fetch_authenticated<C: HttpClient>(
    client: &mut C,
    credentials: &FetchAuth,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    max_calls: u32,
) -> Result<FetchReport> {
    fetch_auth(
        client,
        credentials.as_auth(),
        source,
        output,
        cache,
        max_calls,
        false,
        None,
        None,
        false,
    )
}

/// Fetch with no fixed call limit. The limit starts at 50 and grows as the document's
/// elements and body-detail requests are found, so an ordinary document finishes, and it
/// stops at 2000 calls however large the document claims to be. Retries, polling and
/// refetches draw on the same limit and never raise it.
pub fn fetch_with_document_budget<C: HttpClient>(
    client: &mut C,
    credentials: &FetchAuth,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
) -> Result<FetchReport> {
    fetch_auth(
        client,
        credentials.as_auth(),
        source,
        output,
        cache,
        http::AUTO_BASE_CALLS,
        true,
        None,
        None,
        false,
    )
}

/// [`fetch_authenticated`] with `Some(max_calls)`, else [`fetch_with_document_budget`],
/// telling `progress` after each call.
pub fn fetch_watched<'a, C: HttpClient>(
    client: &'a mut C,
    credentials: &'a FetchAuth,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    max_calls: Option<u32>,
    progress: Option<&'a mut dyn FetchProgress>,
) -> Result<FetchReport> {
    fetch_auth(
        client,
        credentials.as_auth(),
        source,
        output,
        cache,
        max_calls.unwrap_or(http::AUTO_BASE_CALLS),
        max_calls.is_none(),
        None,
        progress,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn fetch_auth<'a, C: HttpClient>(
    client: &'a mut C,
    credentials: Auth<'a>,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    max_calls: u32,
    auto: bool,
    after: Option<&Estimate>,
    progress: Option<&'a mut dyn FetchProgress>,
    assembly_step: bool,
) -> Result<FetchReport> {
    check_source(&credentials, source)?;
    credentials.check_bytes(output.as_os_str().to_string_lossy().as_bytes())?;
    let mut session = Session {
        assembly_step,
        origin: source.api_base(),
        client,
        credentials,
        // Calls the estimate already made count against the same limit.
        calls: after.map_or(0, |estimate| estimate.listing_calls),
        max_calls,
        auto,
        progress,
        // Until the fetch counts what is left, the estimate is what it is expected to need.
        needed: after.map(|estimate| estimate.calls),
    };
    let result = fetch_inner(
        &mut session,
        source,
        output,
        cache,
        after.map(|estimate| estimate.mid.as_str()),
    );
    result.map_err(|mut error| {
        error.calls = session.calls;
        error
    })
}

enum Capture {
    Complete(FetchReport),
    Changed(String),
}

struct Fetcher<'a, 'b, C> {
    session: &'a mut Session<'b, C>,
    cache: PathBuf,
    microversion: String,
    content_kind: &'static str,
    file_sources: BTreeMap<String, Value>,
    skew: bool,
    hits: u32,
    files: BTreeMap<String, Vec<u8>>,
    total: usize,
}
impl<C: HttpClient> Fetcher<'_, '_, C> {
    fn record_source(&mut self, name: &str, kind: &str) {
        self.file_sources.insert(
            name.into(),
            json!({"path_kind": kind, "microversion": self.microversion}),
        );
    }

    /// Where the reply to `path` is cached. Workspace replies (variables and the STEP export,
    /// which Onshape serves only from a workspace or version) go to a `w` folder of their
    /// own: they hold for this microversion only once a later check finds the workspace
    /// still at it, and a check that finds it changed deletes the folder.
    pub(super) fn cache_dir(&self, path: &str) -> PathBuf {
        if path.contains("/w/") {
            self.cache.join("w")
        } else {
            self.cache.clone()
        }
    }

    /// Saves each reply as it arrives, so a fetch stopped by the call limit, a network
    /// failure or a restart sends only the calls it is missing when run again.
    fn cache_response(&mut self, file: &Path, bytes: &[u8]) -> Result<()> {
        if let Some(parent) = file.parent() {
            private_dir(parent)?;
        }
        private_write(file, bytes)
    }

    fn cache_file(&self, path: &str, query: &str) -> PathBuf {
        self.cache_dir(path)
            .join(hash(format!("{path}?{query}").as_bytes()))
    }

    /// 1 when [`Self::get`] would send this request, 0 when its reply is cached.
    fn missing(&self, path: &str, query: &str) -> u32 {
        let file = self.cache_file(path, query);
        u32::from(!file.exists() && !file.with_extension("absent").exists())
    }

    fn get(&mut self, path: &str, query: &str, optional: bool) -> Result<Option<Vec<u8>>> {
        let cache_file = self.cache_file(path, query);
        let absent = cache_file.with_extension("absent");
        if optional && absent.exists() {
            self.hits += 1;
            return Ok(None);
        }
        if cache_file.exists() {
            let bytes = read_bounded(&cache_file, MAX_RESPONSE)?;
            self.session.credentials.check_bytes(&bytes)?;
            let value: Value = serde_json::from_slice(&bytes).map_err(|_| response_error())?;
            self.session.credentials.check_json(&value)?;
            privacy(&value)?;
            check_microversion(&value, &self.microversion)?;
            self.hits += 1;
            return Ok(Some(bytes));
        }
        let response = self.session.request("GET", path, query, &[])?;
        if optional && response.status == 404 {
            self.cache_response(&absent, b"")?;
            return Ok(None);
        }
        if !(200..300).contains(&response.status) {
            return Err(response_error());
        }
        let value: Value = serde_json::from_slice(&response.body).map_err(|_| response_error())?;
        self.session.credentials.check_json(&value)?;
        privacy(&value)?;
        if path.contains("/w/") && check_microversion(&value, &self.microversion).is_err() {
            // The workspace has moved on; this attempt ends as changed, so keep nothing.
            self.skew = true;
        } else {
            check_microversion(&value, &self.microversion)?;
            self.cache_response(&cache_file, &response.body)?;
        }
        Ok(Some(response.body))
    }
    fn json(&mut self, path: &str, query: &str) -> Result<Value> {
        let bytes = self.get(path, query, false)?.ok_or_else(response_error)?;
        serde_json::from_slice(&bytes).map_err(|_| response_error())
    }
    fn add(&mut self, name: String, bytes: Vec<u8>) -> Result<()> {
        self.session.credentials.check_bytes(&bytes)?;
        let total = self
            .total
            .checked_add(bytes.len())
            .ok_or_else(response_error)?;
        if total > MAX_TOTAL || self.files.len() >= 10000 {
            return Err(Error::new(
                ErrorKind::Limit,
                "The Onshape bundle exceeds 512 MiB or 10,000 files; fetch a smaller element.",
            ));
        }
        self.total = total;
        self.record_source(&name, self.content_kind);
        self.files.insert(name, bytes);
        Ok(())
    }
    fn raw(
        &mut self,
        path: &str,
        query: &str,
        name: String,
        optional: bool,
    ) -> Result<Option<Value>> {
        let Some(bytes) = self.get(path, query, optional)? else {
            return Ok(None);
        };
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| response_error())?;
        privacy(&value)?;
        let kind = if path.contains("/w/") {
            "w"
        } else {
            self.content_kind
        };
        self.add(name.clone(), bytes)?;
        self.record_source(&name, kind);
        Ok(Some(value))
    }
}

fn check_source(credentials: &Auth<'_>, source: &DocumentUrl) -> Result<()> {
    if let Auth::ApiKeys(keys) = credentials {
        check_key_host(keys.host(), &source.host)?;
    }
    id(&source.document)?;
    id(&source.version)?;
    id(&source.element)?;
    for identifier in [&source.document, &source.version, &source.element] {
        credentials.check_bytes(identifier.as_bytes())?;
    }
    if !matches!(source.kind.as_str(), "w" | "v") {
        return Err(Error::new(
            ErrorKind::Url,
            "Choose an Onshape workspace or version URL.",
        ));
    }
    Ok(())
}

/// The microversion to fetch, and the private folder for this account's cache. A workspace
/// must be resolved again: caching its mutable head would return stale geometry. Versions are
/// immutable, so their resolution may safely be reused without any API call.
fn resolve<C: HttpClient>(
    session: &mut Session<'_, C>,
    source: &DocumentUrl,
    cache: &Path,
) -> Result<(PathBuf, String)> {
    let scope = source.cache_scope(cache, &session.credentials.scope());
    private_dir(&scope)?;
    let resolution = scope.join(format!(
        "{}-{}-{}-resolution.json",
        source.document, source.kind, source.version
    ));
    // A workspace fetch that stopped before it finished (call limit, network, a restart)
    // carries on at the microversion it started from, so its saved replies all still apply.
    // The closing microversion check then proves the workspace never moved, or starts over.
    let unfinished = unfinished_path(&scope, source);
    let mid = if source.kind == "v" && resolution.exists() {
        String::from_utf8(read_bounded(&resolution, 128)?).map_err(|_| response_error())?
    } else if source.kind == "w" && unfinished.exists() {
        String::from_utf8(read_bounded(&unfinished, 128)?).map_err(|_| response_error())?
    } else {
        let mid = current_microversion(session, source)?;
        if source.kind == "v" {
            private_write(&resolution, mid.as_bytes())?;
        }
        mid
    };
    Ok((scope, id(&mid).map_err(|_| response_error())?))
}

/// Where a workspace fetch records the microversion it started from until it finishes.
fn unfinished_path(scope: &Path, source: &DocumentUrl) -> PathBuf {
    scope.join(format!(
        "{}-w-{}-{}-unfinished.json",
        source.document, source.version, source.element
    ))
}

fn fetch_inner<C: HttpClient>(
    session: &mut Session<'_, C>,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    known: Option<&str>,
) -> Result<FetchReport> {
    let (scope, mid) = match known {
        Some(mid) => {
            let scope = source.cache_scope(cache, &session.credentials.scope());
            private_dir(&scope)?;
            (scope, mid.to_owned())
        }
        None => resolve(session, source, cache)?,
    };
    let mut mid = mid;
    let unfinished = unfinished_path(&scope, source);
    let mut hits = 0;
    for attempt in 0..2 {
        if source.kind == "w" {
            private_write(&unfinished, mid.as_bytes())?;
        }
        let captured = capture(
            session,
            source,
            output,
            &scope,
            &mid,
            &mut hits,
            &BTreeSet::from([(source.document.clone(), mid.clone(), source.element.clone())]),
            None,
            None,
        )?;
        match captured {
            Capture::Complete(report) => {
                remove_if_present(&unfinished)?;
                return Ok(report);
            }
            Capture::Changed(current) => {
                if attempt == 1 {
                    remove_if_present(&unfinished)?;
                    return Err(changed_error());
                }
                mid = current;
            }
        }
    }
    remove_if_present(&unfinished)?;
    Err(changed_error())
}

fn remove_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(io_error(error)),
        _ => Ok(()),
    }
}

fn changed_error() -> Error {
    Error::new(
        ErrorKind::Changed,
        "the document changed while fetching; try again, or use a version link",
    )
}

fn current_microversion<C: HttpClient>(
    session: &mut Session<'_, C>,
    source: &DocumentUrl,
) -> Result<String> {
    let path = format!(
        "{API}/documents/d/{}/{}/{}/currentmicroversion",
        source.document, source.kind, source.version
    );
    let response = session.request("GET", &path, "", &[])?;
    if response.status != 200 {
        return Err(response_error());
    }
    let value: Value = serde_json::from_slice(&response.body).map_err(|_| response_error())?;
    session.credentials.check_json(&value)?;
    id(value
        .get("microversion")
        .and_then(Value::as_str)
        .ok_or_else(response_error)?)
    .map_err(|_| response_error())
}

#[allow(clippy::too_many_arguments)]
fn capture<C: HttpClient>(
    session: &mut Session<'_, C>,
    source: &DocumentUrl,
    output: &Path,
    scope: &Path,
    mid: &str,
    hits: &mut u32,
    ancestry: &BTreeSet<(String, String, String)>,
    configuration: Option<&str>,
    linked_document: Option<&str>,
) -> Result<Capture> {
    let content_kind = if source.kind == "v" { "v" } else { "m" };
    let content_id = if source.kind == "v" {
        source.version.as_str()
    } else {
        mid
    };
    let mut fetcher = Fetcher::new(session, scope, source, mid, content_kind);
    let name = document_name(&mut fetcher, source)?;
    let tabs = fetcher.json(
        &format!(
            "{API}/documents/d/{}/{content_kind}/{content_id}/elements",
            source.document
        ),
        "",
    )?;
    let tabs = tabs.as_array().ok_or_else(response_error)?;
    if tabs.len() > 10000 {
        return Err(Error::new(
            ErrorKind::Limit,
            "The Onshape document has too many tabs; fetch a smaller document.",
        ));
    }
    let mut queue = VecDeque::from([source.element.clone()]);
    let mut title = None;
    let mut assembly_step_note = None;
    let mut root_is_assembly = false;
    let mut visited = BTreeSet::new();
    let mut elements = Vec::new();
    let mut external = BTreeSet::new();
    while let Some(eid) = queue.pop_front() {
        if !visited.insert(eid.clone()) {
            continue;
        }
        if visited.len() > 1000 {
            return Err(Error::new(
                ErrorKind::Limit,
                "The Onshape assembly references too many elements; fetch a smaller assembly.",
            ));
        }
        let tab = tabs
            .iter()
            .find(|t| t.get("id").and_then(Value::as_str) == Some(&eid))
            .ok_or_else(response_error)?;
        let kind = tab
            .get("elementType")
            .and_then(Value::as_str)
            .ok_or_else(response_error)?;
        fetcher.session.allow(http::AUTO_ELEMENT_CALLS);
        let tab_name = tab
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(response_error)?;
        if visited.len() == 1 {
            title = bundle_title(&name, Some(tab_name));
            if let (Some(title), Some(progress)) = (&title, fetcher.session.progress.as_mut()) {
                progress.named(title);
            }
        }
        let mut paths = BTreeMap::new();
        match kind {
            "PARTSTUDIO" => {
                let base = format!(
                    "{API}/partstudios/d/{}/{content_kind}/{content_id}/e/{eid}",
                    source.document
                );
                let prefix = format!("partstudios/{eid}");
                let file = format!("{prefix}/features.json");
                let features = fetcher
                    .raw(
                        &format!("{base}/features"),
                        &part_query(
                            "rollbackBarIndex=-1&includeGeometryIds=true&noSketchGeometry=false",
                            configuration,
                            linked_document,
                        ),
                        file.clone(),
                        false,
                    )?
                    .ok_or_else(response_error)?;
                paths.insert("features", file);
                let list = features
                    .get("features")
                    .and_then(Value::as_array)
                    .ok_or_else(response_error)?;
                if list.len() > 10000 {
                    return Err(Error::new(
                        ErrorKind::Limit,
                        "The Onshape Part Studio has too many features; fetch a smaller element.",
                    ));
                }
                derived::capture_references(&mut fetcher, list, scope, ancestry)?;
                let mut wanted = BTreeSet::new();
                for (i, feature) in list.iter().enumerate() {
                    if feature.get("suppressed").and_then(Value::as_bool) != Some(true)
                        && needs_topology(feature, 0)?
                    {
                        wanted.insert(i);
                    }
                }
                // The parts present before and after each part-making feature tell the
                // reader which part, by its name, that feature made.
                for i in part_creators(list) {
                    wanted.insert(i);
                    wanted.insert(i.saturating_add(1));
                }
                // Referenced geometry can omit STEP names. Its final parts snapshot
                // proves the name when the referenced studio has exactly one solid.
                if ancestry.len() > 1 {
                    wanted.insert(list.len());
                }
                fetcher
                    .session
                    .allow(u32::try_from(wanted.len()).unwrap_or(u32::MAX));
                let configuration_path = format!(
                    "{API}/elements/d/{}/{content_kind}/{content_id}/e/{eid}/configuration",
                    source.document
                );
                let variables_path = format!(
                    "{API}/variables/d/{}/{}/{}/e/{eid}/variables",
                    source.document, source.kind, source.version
                );
                const VARIABLES_QUERY: &str = "includeValuesAndReferencedVariables=true";
                if ancestry.len() == 1 && elements.is_empty() {
                    // Count only the calls not already cached, so a continued fetch
                    // estimates what it has left, not the whole document again.
                    let mut rest = wanted
                        .iter()
                        .map(|i| {
                            fetcher.missing(
                                &format!("{base}/bodydetails"),
                                &bodydetails_query(*i, list.len()),
                            )
                        })
                        .sum::<u32>();
                    rest += fetcher.missing(&configuration_path, "");
                    rest += fetcher.missing(&variables_path, VARIABLES_QUERY);
                    rest += fetcher.missing(&format!("{base}/sketches"), "");
                    if !sketch_only(list) {
                        rest += fetcher.step_calls_missing(
                            source,
                            &eid,
                            configuration,
                            linked_document,
                        )?;
                    }
                    if source.kind == "w" {
                        rest += 1;
                    }
                    fetcher.session.needed = Some(fetcher.session.calls.saturating_add(rest));
                }
                let mut indices = Vec::new();
                for i in wanted {
                    let file = format!("{prefix}/bodydetails/{i}.json");
                    fetcher.raw(
                        &format!("{base}/bodydetails"),
                        &part_query(
                            &bodydetails_query(i, list.len()),
                            configuration,
                            linked_document,
                        ),
                        file,
                        false,
                    )?;
                    indices.push(i);
                }
                let index = format!("{prefix}/bodydetails/index.json");
                fetcher.add(
                    index.clone(),
                    serde_json::to_vec(&indices).map_err(|_| response_error())?,
                )?;
                paths.insert("bodydetails", index);
                let config = format!("{prefix}/configuration.json");
                if fetcher
                    .raw(
                        &configuration_path,
                        &part_query("", configuration, linked_document),
                        config.clone(),
                        true,
                    )?
                    .is_some()
                {
                    paths.insert("configuration", config);
                }
                let variables = format!("{prefix}/variables.json");
                if fetcher
                    .raw(
                        &variables_path,
                        &part_query(VARIABLES_QUERY, configuration, linked_document),
                        variables.clone(),
                        true,
                    )?
                    .is_some()
                {
                    paths.insert("variables", variables);
                }
                if !sketch_only(list) {
                    let step = format!("{prefix}/export.step");
                    fetcher.export_step(source, &eid, &step, configuration, linked_document)?;
                    paths.insert("step", step);
                }
                let sketches = format!("{prefix}/sketches.json");
                fetcher.raw(
                    &format!("{base}/sketches"),
                    &part_query("", configuration, linked_document),
                    sketches.clone(),
                    false,
                )?;
                paths.insert("sketches", sketches);
            }
            "ASSEMBLY" => {
                root_is_assembly |= eid == source.element;
                let base = format!(
                    "{API}/assemblies/d/{}/{content_kind}/{content_id}/e/{eid}",
                    source.document
                );
                let definition = format!("assemblies/{eid}/definition.json");
                let data = fetcher
                    .raw(
                        &base,
                        "includeMateFeatures=true&includeMateConnectors=true",
                        definition.clone(),
                        false,
                    )?
                    .ok_or_else(response_error)?;
                paths.insert("definition", definition);
                let file = format!("assemblies/{eid}/features.json");
                fetcher.raw(&format!("{base}/features"), "", file.clone(), false)?;
                paths.insert("features", file);
                references(&data, &source.document, mid, &mut queue, &mut external)?;
            }
            _ => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    "This Onshape tab is not supported yet; choose a Part Studio or assembly element.",
                ));
            }
        }
        elements.push(json!({"id": eid, "name": tab_name, "type": kind, "files": paths}));
    }
    // External references are pinned to immutable versions. Capture them under
    // references/ so the assembly bundle remains self-contained.
    let mut captured_prefixes = BTreeSet::new();
    for (document, element, external_version, external_mid, configuration, linked_document) in
        external.clone()
    {
        let config_segment = configuration
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|value| {
                hash(value.as_bytes())
                    .get(..16)
                    .map(|hash| format!("config-{hash}"))
                    .ok_or_else(response_error)
            })
            .transpose()?;
        let prefix = match config_segment {
            Some(config) => format!("references/{document}/{external_version}/{element}/{config}/"),
            None => format!("references/{document}/{external_version}/{element}/"),
        };
        if !captured_prefixes.insert(prefix.clone()) {
            continue;
        }
        fetcher.session.allow(http::AUTO_ELEMENT_CALLS);
        let identity = (document.clone(), external_mid.clone(), element.clone());
        if ancestry.contains(&identity) || ancestry.len() >= 8 {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "External Part Studios repeat a reference or exceed eight levels; fetch an assembly without a reference cycle.",
            ));
        }
        let source = DocumentUrl {
            host: source.host.clone(),
            document: document.clone(),
            kind: "v".into(),
            version: external_version.clone(),
            element: element.clone(),
        };
        let mut chain = ancestry.clone();
        chain.insert(identity);
        let directory = tempfile::tempdir_in(scope).map_err(io_error)?;
        let output = directory.path().join("reference.onshape-bundle");
        let mut reference_hits = 0;
        let Capture::Complete(_) = capture(
            fetcher.session,
            &source,
            &output,
            scope,
            &external_mid,
            &mut reference_hits,
            &chain,
            configuration.as_deref(),
            linked_document.as_deref(),
        )?
        else {
            return Err(changed_error());
        };
        fetcher.hits += reference_hits;
        let bytes = read_bounded(&output, MAX_TOTAL as u64)?;
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(io_error)?;
        if archive.len() > 4096 {
            return Err(response_error());
        }
        let mut reference_sources = BTreeMap::new();
        for i in 0..archive.len() {
            let mut member = archive.by_index(i).map_err(io_error)?;
            let mut data = Vec::new();
            member
                .by_ref()
                .take(MAX_TOTAL as u64 + 1)
                .read_to_end(&mut data)
                .map_err(io_error)?;
            let name = member.name().map_err(io_error)?.into_owned();
            if name == "manifest.json" {
                let manifest: Value =
                    serde_json::from_slice(&data).map_err(|_| response_error())?;
                if let Some(sources) = manifest.get("file_sources").and_then(Value::as_object) {
                    reference_sources.extend(
                        sources
                            .iter()
                            .map(|(path, source)| (path.clone(), source.clone())),
                    );
                }
            }
            fetcher.add(format!("{prefix}{name}"), data)?;
        }
        for (path, source) in reference_sources {
            fetcher
                .file_sources
                .insert(format!("{prefix}{path}"), source);
        }
    }
    if root_is_assembly && fetcher.session.assembly_step {
        // Preserve the final workspace consistency check even when optional polling
        // reaches the call ceiling.
        let ceiling = fetcher.session.max_calls;
        if source.kind == "w" {
            fetcher.session.max_calls = ceiling.saturating_sub(1);
        }
        if let Err(error) = fetcher.export_assembly_step(source, &source.element, "assembly.step") {
            assembly_step_note = Some(format!(
                "The assembly STEP could not be fetched: {}. Bundle conversion is still available.",
                error.message
            ));
        }
        fetcher.session.max_calls = ceiling;
    }
    if source.kind == "w" {
        let final_mid = current_microversion(fetcher.session, source)?;
        let workspace = fetcher.cache.join("w");
        if final_mid != mid || fetcher.skew {
            // Some workspace replies may postdate the change; none of them can be trusted.
            if workspace.exists() {
                std::fs::remove_dir_all(&workspace).map_err(io_error)?;
            }
            return Ok(Capture::Changed(final_mid));
        }
    }
    *hits += fetcher.hits;
    fetcher.record_source("manifest.json", content_kind);
    let manifest = json!({"schema": "dutchman.onshape-bundle/1", "fetched_at": timestamp(fetcher.session.client.now()), "fetcher": format!("dutchman {}", crate::BUILD_VERSION), "api_version": "v17", "document": {"id": source.document, "name": name, "workspace_or_version": source.kind, "wvid": source.version, "microversion": mid}, "root_element": source.element, "elements": elements, "external": external.into_iter().map(|(d,e,v,m,configuration,link_document_id)| json!({"documentId":d,"elementId":e,"versionId":v,"microversionId":m,"configuration":configuration,"linkDocumentId":link_document_id})).collect::<Vec<_>>(), "calls": fetcher.session.calls, "consistent": true, "file_sources": fetcher.file_sources});
    privacy(&manifest)?;
    fetcher.add(
        "manifest.json".into(),
        serde_json::to_vec_pretty(&manifest).map_err(|_| response_error())?,
    )?;
    write_bundle(output, &fetcher.files)?;
    let mut assembly_step = None;
    if let Some(bytes) = fetcher.files.get("assembly.step") {
        let target = output.with_extension("step");
        if target.exists() {
            assembly_step_note = Some("The assembly STEP was kept in the bundle; the STEP beside it already exists. Use Save STEP to choose where to save it.".into());
        } else if let Err(error) = write_attachment(&target, bytes) {
            assembly_step_note = Some(format!(
                "The assembly STEP was kept in the bundle but could not be saved beside it: {}.",
                error.message
            ));
        } else {
            assembly_step = Some(target);
        }
    }
    Ok(Capture::Complete(FetchReport {
        assembly_step_note,
        assembly_step,
        output: output.into(),
        title,
        microversion: mid.into(),
        calls: fetcher.session.calls,
        cache_hits: *hits,
    }))
}

impl<'a, 'b, C: HttpClient> Fetcher<'a, 'b, C> {
    fn new(
        session: &'a mut Session<'b, C>,
        scope: &Path,
        source: &DocumentUrl,
        mid: &str,
        content_kind: &'static str,
    ) -> Self {
        Self {
            session,
            cache: scope.join(&source.document).join(mid),
            microversion: mid.into(),
            content_kind,
            file_sources: BTreeMap::new(),
            skew: false,
            hits: 0,
            files: BTreeMap::new(),
            total: 0,
        }
    }

    /// Whether a reply is already cached, so reading it costs no call.
    fn is_cached(&self, path: &str, query: &str) -> bool {
        self.missing(path, query) == 0
    }
}

/// The document's name, from the cache when it is there and otherwise from one call.
fn document_name<C: HttpClient>(
    fetcher: &mut Fetcher<'_, '_, C>,
    source: &DocumentUrl,
) -> Result<String> {
    private_dir(&fetcher.cache)?;
    let document_path = fetcher.cache.join("document-name.json");
    if document_path.exists() {
        return serde_json::from_slice(&read_bounded(&document_path, MAX_RESPONSE)?)
            .map_err(|_| response_error());
    }
    let response = fetcher.session.request(
        "GET",
        &format!("{API}/documents/{}", source.document),
        "",
        &[],
    )?;
    if response.status != 200 {
        return Err(response_error());
    }
    let value: Value = serde_json::from_slice(&response.body).map_err(|_| response_error())?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(response_error)?
        .to_owned();
    fetcher.session.credentials.check_bytes(name.as_bytes())?;
    let bytes = serde_json::to_vec(&name).map_err(|_| response_error())?;
    fetcher.session.credentials.check_bytes(&bytes)?;
    private_write(&document_path, &bytes)?;
    Ok(name)
}

/// Calls a STEP export usually takes: the request, one poll, and the download.
const STEP_CALLS: u32 = 3;

/// The body-detail query for the state before feature `index`; past the last feature is
/// the final state, which -1 asks for.
fn bodydetails_query(index: usize, features: usize) -> String {
    let bar = if index >= features {
        "-1".to_owned()
    } else {
        index.to_string()
    };
    format!("rollbackBarIndex={bar}&includeGeometricData=true")
}

fn check_microversion(value: &Value, expected: &str) -> Result<()> {
    if value.get("microversionSkew").and_then(Value::as_bool) == Some(true)
        || value.get("isComplete").and_then(Value::as_bool) == Some(false)
    {
        return Err(response_error());
    }
    for field in ["sourceMicroversion", "microversionId"] {
        if let Some(version) = value.get(field) {
            let actual = version
                .as_str()
                .or_else(|| version.get("theId").and_then(Value::as_str));
            if actual != Some(expected) {
                return Err(response_error());
            }
        }
    }
    Ok(())
}

// Known non-body features can be captured without asking the export service
// to translate a Part Studio with no bodies. Unknown features still need STEP.
fn sketch_only(features: &[Value]) -> bool {
    !features.is_empty()
        && features.iter().all(|feature| {
            feature.get("suppressed").and_then(Value::as_bool) == Some(true)
                || feature.get("parentSuppressed").and_then(Value::as_bool) == Some(true)
                || matches!(
                    feature.get("featureType").and_then(Value::as_str),
                    Some("newSketch" | "assignVariable")
                )
        })
}

/// The ordinals of the unsuppressed features that make new parts.
fn part_creators(features: &[Value]) -> Vec<usize> {
    features
        .iter()
        .enumerate()
        .filter(|(_, feature)| {
            feature.get("suppressed").and_then(Value::as_bool) != Some(true)
                && matches!(
                    feature.get("featureType").and_then(Value::as_str),
                    Some("extrude" | "revolve" | "derived" | "importDerived")
                )
                && (matches!(
                    feature.get("featureType").and_then(Value::as_str),
                    Some("derived" | "importDerived")
                ) || feature
                    .get("parameters")
                    .and_then(Value::as_array)
                    .is_some_and(|parameters| {
                        parameters.iter().any(|p| {
                            p.get("parameterId").and_then(Value::as_str) == Some("operationType")
                                && p.get("value").and_then(Value::as_str) == Some("NEW")
                        })
                    }))
        })
        .map(|(i, _)| i)
        .collect()
}

fn needs_topology(value: &Value, depth: usize) -> Result<bool> {
    if depth > 100 {
        return Err(response_error());
    }
    match value {
        Value::Object(map) => {
            let query = map
                .get("btType")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if query.contains("Query") && !query.contains("Parameter") && !query.contains("Sketch")
            {
                return Ok(true);
            }
            for child in map.values() {
                if needs_topology(child, depth + 1)? {
                    return Ok(true);
                }
            }
        }
        Value::Array(list) => {
            for child in list {
                if needs_topology(child, depth + 1)? {
                    return Ok(true);
                }
            }
        }
        _ => {}
    }
    Ok(false)
}

type ExternalReference = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

fn references(
    value: &Value,
    did: &str,
    mid: &str,
    queue: &mut VecDeque<String>,
    external: &mut BTreeSet<ExternalReference>,
) -> Result<()> {
    let root = value.get("rootAssembly").ok_or_else(response_error)?;
    let mut instances = Vec::new();
    instances.extend(
        root.get("instances")
            .and_then(Value::as_array)
            .ok_or_else(response_error)?,
    );
    for subassembly in value
        .get("subAssemblies")
        .and_then(Value::as_array)
        .ok_or_else(response_error)?
    {
        instances.extend(
            subassembly
                .get("instances")
                .and_then(Value::as_array)
                .ok_or_else(response_error)?,
        );
    }
    for instance in instances {
        if let Value::Object(map) = instance {
            if let (Some(d), Some(e)) = (
                map.get("documentId").and_then(Value::as_str),
                map.get("elementId").and_then(Value::as_str),
            ) {
                let d = id(d).map_err(|_| response_error())?;
                let e = id(e).map_err(|_| response_error())?;
                let m = map
                    .get("documentMicroversion")
                    .or_else(|| map.get("microversionId"))
                    .and_then(Value::as_str)
                    .unwrap_or(mid);
                if d == did {
                    if m != mid {
                        return Err(Error::new(
                            ErrorKind::Unsupported,
                            "An assembly reference uses a different microversion; a single-microversion bundle is not supported yet for this assembly.",
                        ));
                    }
                    if queue.len() >= 10000 {
                        return Err(response_error());
                    }
                    queue.push_back(e);
                } else {
                    let version = map
                        .get("documentVersion")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            Error::new(
                                ErrorKind::Unsupported,
                                "Onshape did not provide a version for an external assembly reference; fetch an assembly with versioned references.",
                            )
                        })?;
                    let m = map
                        .get("documentMicroversion")
                        .or_else(|| map.get("microversionId"))
                        .and_then(Value::as_str)
                        .ok_or_else(response_error)?;
                    let configuration = map
                        .get("configuration")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .map(|value| {
                            if value.len() > 16 * 1024 {
                                Err(response_error())
                            } else {
                                Ok(value.to_owned())
                            }
                        })
                        .transpose()?;
                    let linked_document = map
                        .get("linkDocumentId")
                        .and_then(Value::as_str)
                        .map(id)
                        .transpose()?;
                    if map.get("type").and_then(Value::as_str) == Some("Assembly") && d != did {
                        return Err(Error::new(
                            ErrorKind::Unsupported,
                            "External assembly references are not supported yet; fetch an assembly without external assemblies.",
                        ));
                    }
                    external.insert((
                        d,
                        e,
                        id(version).map_err(|_| response_error())?,
                        id(m).map_err(|_| response_error())?,
                        configuration,
                        linked_document,
                    ));
                }
            }
        }
    }
    Ok(())
}

fn privacy(value: &Value) -> Result<()> {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                if [
                    "accesskey",
                    "secretkey",
                    "access_key",
                    "secret_key",
                    "authorization",
                    "token",
                    "accesstoken",
                    "accountid",
                    "account_id",
                    "account",
                    "user_id",
                    "userid",
                    "user",
                    "username",
                    "user_name",
                    "email",
                    "emailaddress",
                    "useremail",
                    "owner",
                    "creator",
                    "createdby",
                    "modifiedby",
                    "lastmodifyinguser",
                    "refresh_token",
                    "refreshtoken",
                    "access_token",
                ]
                .contains(&key.to_ascii_lowercase().as_str())
                {
                    return Err(Error::new(
                        ErrorKind::Privacy,
                        "Onshape returned account or credential fields; this response cannot be stored verbatim in a bundle. Nothing from this response was bundled.",
                    ));
                }
                privacy(value)?;
            }
        }
        Value::Array(list) => {
            for value in list {
                privacy(value)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn read_bounded(path: &Path, cap: u64) -> Result<Vec<u8>> {
    let file = std::fs::File::open(path).map_err(io_error)?;
    let mut bytes = Vec::new();
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if bytes.len() as u64 > cap {
        return Err(Error::new(
            ErrorKind::Limit,
            "The Onshape cache file exceeds its size limit; remove it and retry.",
        ));
    }
    Ok(bytes)
}
fn private_dir(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(io_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map_err(io_error)?;
    }
    Ok(())
}
fn private_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(io_error)?;
    file.write_all(bytes).map_err(io_error)?;
    file.persist(path).map_err(io_error)?;
    Ok(())
}
fn write_bundle(path: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(io_error)?;
    {
        let mut zip = zip::ZipWriter::new(file.as_file_mut());
        for (name, bytes) in files {
            zip.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .map_err(io_error)?;
            zip.write_all(bytes).map_err(io_error)?;
        }
        zip.finish().map_err(io_error)?;
    }
    file.persist(path).map_err(io_error)?;
    Ok(())
}
fn timestamp(now: std::time::SystemTime) -> String {
    // HTTP-date already supplies a checked calendar conversion; rearrange its fields to RFC 3339.
    let date = httpdate::fmt_http_date(now);
    let fields: Vec<_> = date.split_whitespace().collect();
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|m| Some(m) == fields.get(2))
    .map_or(1, |m| m + 1);
    format!(
        "{}-{month:02}-{}T{}Z",
        fields.get(3).unwrap_or(&"1970"),
        fields.get(1).unwrap_or(&"01"),
        fields.get(4).unwrap_or(&"00:00:00")
    )
}

fn write_attachment(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or_else(|| Path::new(".")))
        .map_err(io_error)?;
    temp.write_all(bytes).map_err(io_error)?;
    temp.as_file().sync_all().map_err(io_error)?;
    temp.persist_noclobber(path)
        .map_err(|e| io_error(e.error))?;
    Ok(())
}

/// Fetch with an explicit optional assembly STEP and the same hard call ceiling.
#[allow(clippy::too_many_arguments)]
pub fn fetch_authenticated_with_assembly_step<C: HttpClient>(
    client: &mut C,
    credentials: &FetchAuth,
    source: &DocumentUrl,
    output: &Path,
    cache: &Path,
    max_calls: u32,
    assembly_step: bool,
) -> Result<FetchReport> {
    fetch_auth(
        client,
        credentials.as_auth(),
        source,
        output,
        cache,
        max_calls,
        false,
        None,
        None,
        assembly_step,
    )
}

#[cfg(test)]
mod optional_step_tests {
    use super::*;

    #[test]
    fn rejected_optional_attachment_leaves_capacity_for_the_bundle_manifest() {
        let credentials =
            Credentials::new("testACCESS123456".into(), "testSECRET567890".into()).unwrap();
        let mut client = NetworkClient::default();
        let mut session = Session {
            origin: format!("https://{DEFAULT_HOST}"),
            assembly_step: false,
            client: &mut client,
            credentials: Auth::ApiKeys(&credentials),
            calls: 0,
            max_calls: 0,
            auto: false,
            progress: None,
            needed: None,
        };
        let source = DocumentUrl {
            host: DEFAULT_HOST.into(),
            document: "1".repeat(24),
            kind: "v".into(),
            version: "2".repeat(24),
            element: "3".repeat(24),
        };
        let mut fetcher = Fetcher::new(&mut session, Path::new("."), &source, "synthetic", "v");
        // Model a nearly full bundle without allocating its contents.
        fetcher.total = MAX_TOTAL - 32;
        assert!(fetcher.add("assembly.step".into(), vec![0; 33]).is_err());
        assert_eq!(fetcher.total, MAX_TOTAL - 32);
        assert!(!fetcher.files.contains_key("assembly.step"));
        fetcher.add("manifest.json".into(), b"{}".to_vec()).unwrap();
        assert_eq!(fetcher.total, MAX_TOTAL - 30);
    }
}
