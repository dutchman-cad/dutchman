//! Conversion-local reuse of immutable stored-state reads. No cache survives a conversion.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::rc::Rc;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::design::edit::state_view::{ResolvedState, StateResolutionError};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::CadIr;
use sha2::{Digest, Sha256};

use super::Projected;
use crate::Report;

type Document = [u8; 32];
type Key = (Document, String, u64);
type Read = Result<Rc<ResolvedState>, StateResolutionError>;
type Projection = (Option<(serde_json::Value, Projected)>, Report);
const MAX_ENTRIES: usize = 8192;
const MAX_BYTES: usize = 256 * 1024 * 1024;
const MAX_FAILURES: usize = 8192;
const MAX_KEY_BYTES: usize = 4096;
const MAX_PROJECTION_BYTES: usize = 128 * 1024 * 1024;

#[derive(Default)]
struct Cache {
    states: BTreeMap<Key, (Rc<ResolvedState>, usize, u64)>,
    order: BTreeMap<u64, Key>,
    clock: u64,
    failures: BTreeMap<Key, StateResolutionError>,
    projection: Option<(Document, Projection)>,
    projection_bytes: usize,
    #[cfg(test)]
    projection_scans: BTreeMap<Document, bool>,
    derived: BTreeMap<Key, (Rc<super::states::ProjectionState>, usize)>,
    derived_bytes: usize,
    derived_hits: usize,
    derived_refused: usize,
    document_keys: BTreeSet<Document>,
    fingerprints: usize,
    binding_entries: usize,
    body_counts: BTreeMap<Key, usize>,
    bytes: usize,
    peak: usize,
    hits: usize,
    misses: usize,
    evictions: usize,
    oversized: usize,
}

impl Cache {
    #[cfg(test)]
    fn next_projection_scan(&mut self, document: Document) -> bool {
        if let Some(reverse) = self.projection_scans.get_mut(&document) {
            let current = *reverse;
            *reverse = !current;
            current
        } else {
            if self.projection_scans.len() < MAX_FAILURES {
                self.projection_scans.insert(document, true);
            }
            false
        }
    }

    fn next_stamp(&mut self) -> u64 {
        if let Some(next) = self.clock.checked_add(1) {
            self.clock = next;
        } else {
            // The cache has at most MAX_ENTRIES timestamps. Rebase in LRU order
            // rather than letting an exhausted counter collide with a live key.
            let order = std::mem::take(&mut self.order);
            self.clock = 0;
            for (_, key) in order {
                if let Some((_, _, stamp)) = self.states.get_mut(&key) {
                    self.clock = self.clock.saturating_add(1);
                    *stamp = self.clock;
                    self.order.insert(self.clock, key);
                }
            }
            self.clock = self.clock.saturating_add(1);
        }
        self.clock
    }

    fn read(&mut self, key: Key, resolve: impl FnOnce() -> Read) -> Read {
        self.read_bounded(key, MAX_BYTES, resolve)
    }

    fn read_bounded(&mut self, key: Key, budget: usize, resolve: impl FnOnce() -> Read) -> Read {
        let budget = budget.saturating_sub(self.derived_bytes);
        let now = self.next_stamp();
        if let Some(error) = self.failures.get(&key) {
            self.hits = self.hits.saturating_add(1);
            return Err(error.clone());
        }
        if let Some((state, _, stamp)) = self.states.get_mut(&key) {
            self.hits = self.hits.saturating_add(1);
            self.order.remove(stamp);
            *stamp = now;
            self.order.insert(now, key);
            return Ok(Rc::clone(state));
        }
        self.misses = self.misses.saturating_add(1);
        let result = resolve();
        if key.1.len() > MAX_KEY_BYTES {
            return result;
        }
        match &result {
            Ok(state) => {
                if self.body_counts.len() < MAX_FAILURES {
                    let count = state
                        .records()
                        .bodies
                        .iter()
                        .map(|body| body.id.as_str())
                        .collect::<BTreeSet<_>>()
                        .len();
                    self.body_counts.insert(key.clone(), count);
                }
                // Wire bytes are a retention budget, not a claim about allocator RSS.
                // Oversized snapshots are returned to their caller without retention.
                let bytes = state_bytes(state);
                if bytes <= budget {
                    while self.states.len() >= MAX_ENTRIES
                        || self.bytes.saturating_add(bytes) > budget
                    {
                        let Some((_, old)) = self.order.pop_first() else {
                            break;
                        };
                        if let Some((_, held, _)) = self.states.remove(&old) {
                            self.bytes = self.bytes.saturating_sub(held);
                            self.evictions = self.evictions.saturating_add(1);
                        }
                    }
                    self.bytes = self.bytes.saturating_add(bytes);
                    self.states
                        .insert(key.clone(), (Rc::clone(state), bytes, now));
                    self.order.insert(now, key);
                    self.peak = self.peak.max(self.states.len());
                } else {
                    self.oversized = self.oversized.saturating_add(1);
                }
            }
            Err(error)
                if self.failures.len() < MAX_FAILURES
                    && error.to_string().len() <= MAX_KEY_BYTES =>
            {
                self.failures.insert(key, error.clone());
            }
            Err(_) => {}
        }
        result
    }
}

#[derive(Default)]
struct ByteCount(usize, usize);
impl Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.1.saturating_sub(self.0) {
            return Err(std::io::Error::other("cache retention budget exceeded"));
        }
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn state_bytes(state: &ResolvedState) -> usize {
    let mut count = ByteCount(0, MAX_BYTES);
    if serde_json::to_writer(&mut count, state.records()).is_err() {
        return usize::MAX;
    }
    for entry in state.names() {
        if serde_json::to_writer(&mut count, &entry).is_err() {
            return usize::MAX;
        }
    }
    for entry in state.owners() {
        if serde_json::to_writer(&mut count, &entry).is_err() {
            return usize::MAX;
        }
    }
    for entry in state.members() {
        if serde_json::to_writer(&mut count, &entry).is_err() {
            return usize::MAX;
        }
    }
    for entry in state.instance_bodies() {
        if serde_json::to_writer(&mut count, &entry).is_err() {
            return usize::MAX;
        }
    }
    for entry in state.poses() {
        if serde_json::to_writer(&mut count, &entry).is_err() {
            return usize::MAX;
        }
    }
    count.0
}

struct Fingerprint(Sha256);
impl Write for Fingerprint {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn document(ir: &CadIr) -> Option<Document> {
    // Recomputed at immutable scope boundaries, never per pick. Moving a CadIr
    // between decode and Model changes its address but not its content key.
    let mut hash = Fingerprint(Sha256::new());
    serde_json::to_writer(&mut hash, ir).ok()?;
    Some(hash.0.finalize().into())
}

fn scope_document(ir: &CadIr) -> Option<Document> {
    let key = document(ir)?;
    CONTEXT.with(|slot| {
        if let Some(context) = slot.borrow().as_ref() {
            let mut cache = context.cache.borrow_mut();
            cache.fingerprints = cache.fingerprints.saturating_add(1);
            if cache.document_keys.len() < MAX_FAILURES {
                cache.document_keys.insert(key);
            }
        }
    });
    Some(key)
}

#[derive(Clone)]
struct Binding {
    address: usize,
    document: Document,
    stage: &'static str,
}
#[derive(Default)]
struct Context {
    cache: Rc<RefCell<Cache>>,
    binding: Option<Binding>,
}
thread_local! { static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) }; }

/// Own a cache for one conversion, restoring any enclosing conversion on drop.
pub(crate) struct Session(Option<Context>);
impl Session {
    pub(crate) fn enter() -> Self {
        note_session_start();
        Self(CONTEXT.with(|slot| slot.replace(Some(Context::default()))))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        CONTEXT.with(|slot| {
            slot.replace(self.0.take());
        });
    }
}
struct Restore(Option<Binding>);
impl Drop for Restore {
    fn drop(&mut self) {
        CONTEXT.with(|slot| {
            if let Some(context) = slot.borrow_mut().as_mut() {
                context.binding = self.0.take();
            }
        });
    }
}

/// Bind an immutable IR to the current conversion. The borrow spans the callback;
/// no address-only cache entry escapes it. Mutated/cloned documents are fingerprinted anew.
#[doc(hidden)]
pub fn with_document<T>(ir: &CadIr, stage: &'static str, work: impl FnOnce() -> T) -> T {
    let has_context = CONTEXT.with(|slot| slot.borrow().is_some());
    let _local = (!has_context).then(Session::enter);
    let address = std::ptr::from_ref(ir) as usize;
    let existing = CONTEXT.with(|slot| {
        let slot = slot.borrow();
        let context = slot.as_ref()?;
        let mut cache = context.cache.borrow_mut();
        cache.binding_entries = cache.binding_entries.saturating_add(1);
        context.binding.clone()
    });
    if existing
        .as_ref()
        .is_some_and(|binding| binding.address == address && binding.stage == stage)
    {
        return work();
    }
    let key = existing
        .as_ref()
        .filter(|b| b.address == address)
        .map(|b| b.document)
        .or_else(|| scope_document(ir));
    let Some(key) = key else {
        return work();
    };
    let previous = CONTEXT.with(|slot| {
        slot.borrow_mut().as_mut().and_then(|c| {
            c.binding.replace(Binding {
                address,
                document: key,
                stage,
            })
        })
    });
    let _restore = Restore(previous);
    work()
}

fn active(ir: &CadIr) -> Option<(Rc<RefCell<Cache>>, Binding)> {
    let address = std::ptr::from_ref(ir) as usize;
    CONTEXT.with(|slot| {
        let slot = slot.borrow();
        let context = slot.as_ref()?;
        let binding = context.binding.as_ref()?.clone();
        (binding.address == address).then(|| (Rc::clone(&context.cache), binding))
    })
}

/// Captured by StateIndex, whose immutable IR borrow spans this handle's lifetime.
/// This also covers writer source views that are not the outer Model's IR address.
pub(super) struct Handle(Rc<RefCell<Cache>>, Binding);
pub(super) fn handle(ir: &CadIr) -> Option<Handle> {
    if let Some((cache, binding)) = active(ir) {
        return Some(Handle(cache, binding));
    }
    let context = CONTEXT.with(|slot| {
        slot.borrow().as_ref().map(|c| {
            (
                Rc::clone(&c.cache),
                c.binding.as_ref().map_or("map", |b| b.stage),
            )
        })
    })?;
    Some(Handle(
        context.0,
        Binding {
            address: std::ptr::from_ref(ir) as usize,
            document: scope_document(ir)?,
            stage: context.1,
        },
    ))
}

/// Profiling history stores bounded keys internally and emits counts only. It is
/// independent of cache sessions so a lost binding/session is observable too.
#[derive(Default, serde::Serialize)]
struct ReuseCounts {
    session_starts: u64,
    requests: u64,
    calls: u64,
    repeated_ids: u64,
    equal_keys: u64,
    different_keys: u64,
    different_documents: u64,
    different_limits: u64,
    unbound_requests: u64,
    unbound_pairs: u64,
    repeat_hits: u64,
    repeat_misses: u64,
    untracked: u64,
    distance_overflow: u64,
    max_calls_between: u64,
    max_requests_between: u64,
    calls_between: BTreeMap<u64, u64>,
    requests_between: BTreeMap<u64, u64>,
}
struct Previous {
    key: Option<Key>,
    request: u64,
    calls_after: u64,
}
#[derive(Default)]
struct ReuseProbe {
    counts: ReuseCounts,
    previous: BTreeMap<String, Previous>,
}
fn count_distance(histogram: &mut BTreeMap<u64, u64>, distance: u64) -> bool {
    if histogram.len() >= MAX_FAILURES && !histogram.contains_key(&distance) {
        return false;
    }
    let count = histogram.entry(distance).or_default();
    *count = count.saturating_add(1);
    true
}
impl ReuseProbe {
    fn observe(&mut self, id: &str, key: Option<Key>, miss: bool) {
        let counts = &mut self.counts;
        counts.requests = counts.requests.saturating_add(1);
        if key.is_none() {
            counts.unbound_requests = counts.unbound_requests.saturating_add(1);
        }
        if let Some(previous) = self.previous.get(id) {
            counts.repeated_ids = counts.repeated_ids.saturating_add(1);
            let calls = counts.calls.saturating_sub(previous.calls_after);
            let requests = counts
                .requests
                .saturating_sub(previous.request)
                .saturating_sub(1);
            counts.max_calls_between = counts.max_calls_between.max(calls);
            counts.max_requests_between = counts.max_requests_between.max(requests);
            if !count_distance(&mut counts.calls_between, calls) {
                counts.distance_overflow = counts.distance_overflow.saturating_add(1);
            }
            if !count_distance(&mut counts.requests_between, requests) {
                counts.distance_overflow = counts.distance_overflow.saturating_add(1);
            }
            match (&previous.key, &key) {
                (Some(before), Some(after)) => {
                    if before == after {
                        counts.equal_keys = counts.equal_keys.saturating_add(1);
                    } else {
                        counts.different_keys = counts.different_keys.saturating_add(1);
                    }
                    if before.0 != after.0 {
                        counts.different_documents = counts.different_documents.saturating_add(1);
                    }
                    if before.2 != after.2 {
                        counts.different_limits = counts.different_limits.saturating_add(1);
                    }
                }
                _ => {
                    counts.unbound_pairs = counts.unbound_pairs.saturating_add(1);
                }
            }
            if miss {
                counts.repeat_misses = counts.repeat_misses.saturating_add(1);
            } else {
                counts.repeat_hits = counts.repeat_hits.saturating_add(1);
            }
        }
        if miss {
            counts.calls = counts.calls.saturating_add(1);
        }
        if id.len() <= MAX_KEY_BYTES
            && (self.previous.contains_key(id) || self.previous.len() < MAX_FAILURES)
        {
            self.previous.insert(
                id.to_owned(),
                Previous {
                    key,
                    request: counts.requests,
                    calls_after: counts.calls,
                },
            );
        } else {
            counts.untracked = counts.untracked.saturating_add(1);
        }
    }
}
thread_local! { static REUSE_PROBE: RefCell<ReuseProbe> = RefCell::new(ReuseProbe::default()); }
fn note_session_start() {
    if std::env::var_os("DUTCHMAN_PROFILE_STATES").is_none() {
        return;
    }
    REUSE_PROBE.with(|probe| {
        let mut probe = probe.borrow_mut();
        probe.counts.session_starts = probe.counts.session_starts.saturating_add(1);
        let event = serde_json::json!({"dutchman_state_reuse":probe.counts});
        let _ = writeln!(std::io::stderr().lock(), "{event}");
    });
}

fn observe_request(id: &str, key: Option<Key>, miss: bool) {
    if std::env::var_os("DUTCHMAN_PROFILE_STATES").is_none() {
        return;
    }
    REUSE_PROBE.with(|probe| {
        let mut probe = probe.borrow_mut();
        probe.observe(id, key, miss);
        let event = serde_json::json!({"dutchman_state_reuse":probe.counts});
        let _ = writeln!(std::io::stderr().lock(), "{event}");
    });
}

pub(super) fn resolve(ir: &CadIr, id: &EvaluationId, limits: &ResourceLimits) -> Read {
    resolve_bound(ir, id, limits, None)
}

pub(super) fn resolve_bound(
    ir: &CadIr,
    id: &EvaluationId,
    limits: &ResourceLimits,
    handle: Option<&Handle>,
) -> Read {
    let binding = handle
        .map(|h| (Rc::clone(&h.0), h.1.clone()))
        .or_else(|| active(ir));
    let stage = binding.as_ref().map_or("map", |(_, b)| b.stage);
    let doc = binding.as_ref().map(|(_, b)| b.document);
    let run = || {
        diagnostic(stage, id.as_str(), doc, "miss", None);
        ir.resolved_evaluation_state(id, limits).map(Rc::new)
    };
    let Some((cache, binding)) = binding else {
        observe_request(id.as_str(), None, true);
        return run();
    };
    let mut cache = cache.borrow_mut();
    let before = cache.misses;
    let key = (
        binding.document,
        id.as_str().to_owned(),
        limits.max_state_chain_depth,
    );
    let miss = !cache.states.contains_key(&key) && !cache.failures.contains_key(&key);
    observe_request(id.as_str(), Some(key.clone()), miss);
    let result = cache.read(key, run);
    diagnostic(
        stage,
        id.as_str(),
        doc,
        if cache.misses == before {
            "hit"
        } else {
            "retained"
        },
        Some(&cache),
    );
    result
}

fn derived_binding(ir: &CadIr, handle: Option<&Handle>) -> Option<(Rc<RefCell<Cache>>, Binding)> {
    handle
        .map(|h| (Rc::clone(&h.0), h.1.clone()))
        .or_else(|| active(ir))
}

pub(super) fn derived_get(
    ir: &CadIr,
    id: &EvaluationId,
    handle: Option<&Handle>,
) -> Option<Rc<super::states::ProjectionState>> {
    let (cache, binding) = derived_binding(ir, handle)?;
    let mut cache = cache.borrow_mut();
    let key = (
        binding.document,
        id.as_str().to_owned(),
        ResourceLimits::default().max_state_chain_depth,
    );
    let result = cache.derived.get(&key).map(|(state, _)| Rc::clone(state));
    if result.is_some() {
        cache.derived_hits = cache.derived_hits.saturating_add(1);
        diagnostic(
            binding.stage,
            id.as_str(),
            Some(binding.document),
            "summary",
            Some(&cache),
        );
    }
    result
}

pub(super) fn derived_put(
    ir: &CadIr,
    id: &EvaluationId,
    handle: Option<&Handle>,
    state: Rc<super::states::ProjectionState>,
) {
    let Some((cache, binding)) = derived_binding(ir, handle) else {
        return;
    };
    let mut cache = cache.borrow_mut();
    let key = (
        binding.document,
        id.as_str().to_owned(),
        ResourceLimits::default().max_state_chain_depth,
    );
    if id.as_str().len() > MAX_KEY_BYTES
        || cache.derived.contains_key(&key)
        || cache.derived.len() >= MAX_FAILURES
    {
        return;
    }
    let mut size = ByteCount(0, MAX_BYTES.saturating_sub(cache.derived_bytes));
    if state.write_cache(&mut size).is_err() {
        cache.derived_refused = cache.derived_refused.saturating_add(1);
        diagnostic(
            binding.stage,
            id.as_str(),
            Some(binding.document),
            "derived_refused",
            Some(&cache),
        );
        return;
    }
    let bytes = size.0;
    while cache
        .bytes
        .saturating_add(cache.derived_bytes)
        .saturating_add(bytes)
        > MAX_BYTES
    {
        let Some((_, old)) = cache.order.pop_first() else {
            return;
        };
        if let Some((_, held, _)) = cache.states.remove(&old) {
            cache.bytes = cache.bytes.saturating_sub(held);
            cache.evictions = cache.evictions.saturating_add(1);
        }
    }
    cache.derived_bytes = cache.derived_bytes.saturating_add(bytes);
    cache.derived.insert(key, (state, bytes));
    diagnostic(
        binding.stage,
        id.as_str(),
        Some(binding.document),
        "derived_saved",
        Some(&cache),
    );
}

/// A previously resolved body count remains usable after full topology eviction.
/// None means uncached; Some(None) is a memoized resolution failure.
pub(super) fn body_count(
    ir: &CadIr,
    id: &EvaluationId,
    limits: &ResourceLimits,
    handle: Option<&Handle>,
) -> Option<Option<usize>> {
    let (cache, binding) = handle
        .map(|h| (Rc::clone(&h.0), h.1.clone()))
        .or_else(|| active(ir))?;
    let cache = cache.borrow();
    let key = (
        binding.document,
        id.as_str().to_owned(),
        limits.max_state_chain_depth,
    );
    let result = if cache.failures.contains_key(&key) {
        Some(None)
    } else {
        cache.body_counts.get(&key).copied().map(Some)
    };
    if result.is_some() {
        diagnostic(
            binding.stage,
            id.as_str(),
            Some(binding.document),
            "summary",
            Some(&cache),
        );
    }
    result
}

pub(super) fn projection(
    ir: &CadIr,
    report: &mut Report,
    work: impl FnOnce(&mut Report, bool) -> Option<(serde_json::Value, Projected)>,
) -> Option<(serde_json::Value, Projected)> {
    let Some((cache, binding)) = active(ir) else {
        return work(report, false);
    };
    let saved = cache
        .borrow()
        .projection
        .as_ref()
        .filter(|(doc, _)| doc == &binding.document)
        .map(|(_, value)| value.clone());
    if let Some((result, saved_report)) = saved {
        projection_diagnostic(true, cache.borrow().projection_bytes, None);
        report.append(saved_report);
        return result;
    }
    // Derived projection states are shared across visits; preserve forward order.
    let reverse = false;
    let mut local = Report::default();
    let result = work(&mut local, reverse);
    let mut size = ByteCount(0, MAX_PROJECTION_BYTES);
    let fits = serde_json::to_writer(&mut size, &result.as_ref().map(|(rows, _)| rows)).is_ok()
        && size.0 <= MAX_PROJECTION_BYTES;
    if fits {
        let mut cache = cache.borrow_mut();
        cache.projection = Some((binding.document, (result.clone(), local.clone())));
        cache.projection_bytes = size.0;
    }
    projection_diagnostic(false, cache.borrow().projection_bytes, Some(reverse));
    report.append(local);
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(super) fn clear_full_states_for_test(ir: &CadIr) {
    let (cache, _) = active(ir).unwrap();
    let mut cache = cache.borrow_mut();
    cache.states.clear();
    cache.order.clear();
    cache.bytes = 0;
}
#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(super) fn stats_for_test(ir: &CadIr) -> (usize, usize, usize, usize, usize) {
    let (cache, _) = active(ir).unwrap();
    let cache = cache.borrow();
    assert!(cache.bytes.saturating_add(cache.derived_bytes) <= MAX_BYTES);
    (
        cache.misses,
        cache.derived_hits,
        cache.document_keys.len(),
        cache.fingerprints,
        cache.binding_entries,
    )
}

fn projection_diagnostic(hit: bool, bytes: usize, reverse: Option<bool>) {
    if std::env::var_os("DUTCHMAN_PROFILE_STATES").is_some() {
        let event = serde_json::json!({"dutchman_projection_cache":{"hit":hit,"retained_wire_bytes":bytes,"reverse_scan":reverse}});
        let _ = writeln!(std::io::stderr().lock(), "{event}");
    }
}

fn diagnostic(
    stage: &str,
    id: &str,
    document: Option<Document>,
    outcome: &str,
    cache: Option<&Cache>,
) {
    if std::env::var_os("DUTCHMAN_PROFILE_STATES").is_none() {
        return;
    }
    let event = serde_json::json!({"dutchman_state_resolution": {
        "stage":stage,"id":id,"document":document,"outcome":outcome,
        "entries":cache.map_or(0, |c| c.states.len()),
        "peak_entries":cache.map_or(0, |c| c.peak),
        "retained_wire_bytes":cache.map_or(0, |c| c.bytes.saturating_add(c.derived_bytes)),
        "derived_entries":cache.map_or(0, |c| c.derived.len()),
        "derived_wire_bytes":cache.map_or(0, |c| c.derived_bytes),
        "derived_hits":cache.map_or(0, |c| c.derived_hits),
        "derived_refused":cache.map_or(0, |c| c.derived_refused),
        "document_setups":cache.map_or(0, |c| c.document_keys.len()),
        "document_fingerprints":cache.map_or(0, |c| c.fingerprints),
        "document_binding_entries":cache.map_or(0, |c| c.binding_entries),
        "summary_entries":cache.map_or(0, |c| c.body_counts.len()),
        "failure_entries":cache.map_or(0, |c| c.failures.len()),
        "evictions":cache.map_or(0, |c| c.evictions),
        "oversized":cache.map_or(0, |c| c.oversized)
    }});
    let _ = writeln!(std::io::stderr().lock(), "{event}");
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
    use super::*;
    fn fixture() -> (CadIr, EvaluationId) {
        let mut ir = CadIr::empty();
        let id: EvaluationId =
            serde_json::from_value(serde_json::json!("test:design:evaluation#1")).unwrap();
        ir.design.evaluations.push(serde_json::from_value(serde_json::json!({
            "id": id, "scope":"test:design:product-definition#1", "status":"current",
            "of":{"kind":"tool","value":"test:design:feature#1"},
            "content":{"base":{"kind":"empty"},"delta":cadmpeg_ir::design::evaluation::StateDelta::default()}
        })).unwrap());
        (ir, id)
    }

    #[test]
    fn reverse_repeated_sweep_reuses_a_byte_bounded_tail() {
        let (ir, id) = fixture();
        let state = Rc::new(
            ir.resolved_evaluation_state(&id, &ResourceLimits::default())
                .unwrap(),
        );
        const COUNT: usize = 597;
        const RETAINED: usize = 177;
        let budget = state_bytes(&state).checked_mul(RETAINED).unwrap();
        let mut cache = Cache::default();
        let document = [0; 32];
        for pass in 0..3 {
            let reverse = cache.next_projection_scan(document);
            assert_eq!(reverse, pass == 1);
            let mut order: Vec<_> = (0..COUNT).collect();
            if reverse {
                order.reverse();
            }
            for n in order {
                cache
                    .read_bounded(
                        (document, format!("test:design:evaluation#{n}"), 1),
                        budget,
                        || Ok(Rc::clone(&state)),
                    )
                    .unwrap();
            }
            assert_eq!(cache.hits, pass * RETAINED);
            assert_eq!(cache.misses, COUNT + pass * (COUNT - RETAINED));
            assert_eq!(cache.peak, RETAINED);
            assert!(cache.bytes <= budget);
        }
        assert!(
            !cache.next_projection_scan([1; 32]),
            "another document starts forward"
        );
    }

    #[test]
    fn repeated_projection_sweep_hits_beyond_the_old_eight_entry_limit() {
        let (ir, id) = fixture();
        let limits = ResourceLimits::default();
        let state = Rc::new(ir.resolved_evaluation_state(&id, &limits).unwrap());
        let mut cache = Cache::default();
        let mut probe = ReuseProbe::default();
        const COUNT: usize = 597;
        for _ in 0..2 {
            for n in 0..COUNT {
                let name = format!("test:design:evaluation#{n}");
                let key = ([0; 32], name.clone(), limits.max_state_chain_depth);
                let miss = !cache.states.contains_key(&key);
                probe.observe(&name, Some(key.clone()), miss);
                let result = cache.read(key, || Ok(Rc::clone(&state))).unwrap();
                assert!(Rc::ptr_eq(&result, &state));
            }
        }
        assert_eq!((cache.misses, cache.hits), (COUNT, COUNT));
        assert_eq!(cache.peak, COUNT);
        assert!(cache.bytes <= MAX_BYTES);
        assert_eq!(cache.evictions, 0);
        assert_eq!(probe.counts.equal_keys, COUNT as u64);
        assert_eq!(probe.counts.different_keys, 0);
        assert_eq!(probe.counts.repeat_hits, COUNT as u64);
        assert_eq!(probe.counts.max_calls_between, (COUNT - 1) as u64);
        assert_eq!(
            probe.counts.requests_between.get(&((COUNT - 1) as u64)),
            Some(&(COUNT as u64))
        );
    }

    #[test]
    fn byte_budget_evicts_the_least_recently_used_snapshot() {
        let (ir, id) = fixture();
        let state = Rc::new(
            ir.resolved_evaluation_state(&id, &ResourceLimits::default())
                .unwrap(),
        );
        let budget = state_bytes(&state).checked_mul(2).unwrap();
        let keys: Vec<_> = (0..3)
            .map(|n| ([0; 32], format!("test:design:evaluation#{n}"), 1))
            .collect();
        let mut cache = Cache::default();
        for key in keys.iter().take(2) {
            cache
                .read_bounded(key.clone(), budget, || Ok(Rc::clone(&state)))
                .unwrap();
        }
        cache.clock = u64::MAX; // Exercise bounded timestamp rebasing as well.
        cache
            .read_bounded(keys[0].clone(), budget, || {
                panic!("the first entry must hit")
            })
            .unwrap();
        cache
            .read_bounded(keys[2].clone(), budget, || Ok(state))
            .unwrap();
        assert!(cache.states.contains_key(&keys[0]));
        assert!(!cache.states.contains_key(&keys[1]));
        assert!(cache.states.contains_key(&keys[2]));
        assert_eq!(cache.evictions, 1);
        assert!(cache.bytes <= budget);
    }

    #[test]
    fn reuse_counts_distinguish_key_changes_and_unbound_reads_without_logging_ids() {
        let mut probe = ReuseProbe::default();
        let first = ([0; 32], "test:private-probe-id#1".to_owned(), 1);
        probe.observe(&first.1, Some(first.clone()), true);
        probe.observe(
            "test:other#1",
            Some(([0; 32], "test:other#1".to_owned(), 1)),
            true,
        );
        probe.observe(&first.1, Some(first.clone()), false);
        probe.observe(&first.1, Some(([1; 32], first.1.clone(), 2)), true);
        probe.observe(&first.1, None, true);
        assert_eq!(probe.counts.equal_keys, 1);
        assert_eq!(probe.counts.different_keys, 1);
        assert_eq!(probe.counts.different_documents, 1);
        assert_eq!(probe.counts.different_limits, 1);
        assert_eq!(probe.counts.unbound_requests, 1);
        assert_eq!(probe.counts.unbound_pairs, 1);
        assert_eq!(probe.counts.calls_between.get(&1), Some(&1));
        assert_eq!(probe.counts.calls_between.get(&0), Some(&2));
        assert!(!serde_json::to_string(&probe.counts)
            .unwrap()
            .contains(&first.1));
    }

    #[test]
    fn document_setup_is_once_for_many_bound_resolver_lookups() {
        let (ir, id) = fixture();
        let _session = Session::enter();
        with_document(&ir, "projection", || {
            for _ in 0..100 {
                with_document(&ir, "projection", || {
                    resolve(&ir, &id, &ResourceLimits::default()).unwrap();
                });
            }
            let (cache, _) = active(&ir).unwrap();
            let cache = cache.borrow();
            assert_eq!(cache.binding_entries, 101);
            assert_eq!(cache.fingerprints, 1);
            assert_eq!(cache.document_keys.len(), 1);
            assert_eq!(cache.misses, 1);
            assert_eq!(cache.hits, 99);
        });
    }

    #[test]
    fn hit_miss_failure_and_limit_keys() {
        let (ir, id) = fixture();
        let limits = ResourceLimits::default();
        let mut cache = Cache::default();
        let key = (
            [0; 32],
            id.as_str().to_owned(),
            limits.max_state_chain_depth,
        );
        let first = cache
            .read(key.clone(), || {
                ir.resolved_evaluation_state(&id, &limits).map(Rc::new)
            })
            .unwrap();
        let second = cache
            .read(key, || panic!("a hit must not resolve"))
            .unwrap();
        assert!(Rc::ptr_eq(&first, &second));
        assert_eq!((cache.hits, cache.misses), (1, 1));
        let missing: EvaluationId =
            serde_json::from_value(serde_json::json!("test:design:evaluation#2")).unwrap();
        let key = (
            [0; 32],
            missing.as_str().to_owned(),
            limits.max_state_chain_depth,
        );
        let failure = cache
            .read(key.clone(), || {
                ir.resolved_evaluation_state(&missing, &limits).map(Rc::new)
            })
            .unwrap_err();
        assert_eq!(
            cache
                .read(key, || panic!("failure must be memoized"))
                .unwrap_err(),
            failure
        );
        assert!(cache
            .read(([0; 32], id.as_str().to_owned(), 0), || Err(
                StateResolutionError::ChainDepthExceeded { limit: 0 }
            ))
            .is_err());
        assert_eq!((cache.hits, cache.misses), (2, 3));
    }

    #[test]
    fn eviction_bounds_full_states_but_retains_counts() {
        let (ir, id) = fixture();
        let limits = ResourceLimits::default();
        let state = Rc::new(ir.resolved_evaluation_state(&id, &limits).unwrap());
        let mut cache = Cache::default();
        for n in 0..MAX_ENTRIES.saturating_add(4) {
            cache
                .read(([0; 32], format!("test:design:evaluation#{n}"), 1), || {
                    Ok(Rc::clone(&state))
                })
                .unwrap();
        }
        assert_eq!(cache.peak, MAX_ENTRIES);
        assert!(cache.bytes <= MAX_BYTES);
        let first = ([0; 32], "test:design:evaluation#0".to_owned(), 1);
        assert!(!cache.states.contains_key(&first));
        assert_eq!(cache.body_counts.get(&first), Some(&0));
    }

    #[test]
    fn oversized_snapshots_are_returned_without_retention() {
        let (ir, id) = fixture();
        let limits = ResourceLimits::default();
        let state = Rc::new(ir.resolved_evaluation_state(&id, &limits).unwrap());
        let mut cache = Cache::default();
        let key = ([0; 32], id.as_str().to_owned(), 1);
        let result = cache
            .read_bounded(key.clone(), 0, || Ok(Rc::clone(&state)))
            .unwrap();
        assert!(Rc::ptr_eq(&result, &state));
        assert!(cache.states.is_empty());
        assert_eq!(cache.bytes, 0);
        assert_eq!(cache.body_counts.get(&key), Some(&0));
    }

    #[test]
    fn immutable_document_moves_share_but_mutations_and_sessions_do_not() {
        let (mut ir, id) = fixture();
        let limits = ResourceLimits::default();
        let first;
        {
            let _session = Session::enter();
            first = with_document(&ir, "decode", || resolve(&ir, &id, &limits).unwrap());
            let moved = ir.clone();
            let shared = with_document(&moved, "writer", || resolve(&moved, &id, &limits).unwrap());
            assert!(Rc::ptr_eq(&first, &shared));
            ir.design.evaluations.first_mut().unwrap().status =
                cadmpeg_ir::design::evaluation::EvaluationStatus::Stale;
            let changed = with_document(&ir, "map", || resolve(&ir, &id, &limits).unwrap());
            assert!(!Rc::ptr_eq(&first, &changed));
        }
        let _session = Session::enter();
        let fresh = with_document(&ir, "writer", || resolve(&ir, &id, &limits).unwrap());
        assert!(!Rc::ptr_eq(&first, &fresh));
    }

    #[test]
    fn source_view_handles_share_without_rebinding_per_pick() {
        let (ir, id) = fixture();
        let source = ir.clone();
        let _session = Session::enter();
        let limits = ResourceLimits::default();
        with_document(&ir, "writer", || {
            let first = resolve(&ir, &id, &limits).unwrap();
            let source_handle = handle(&source).unwrap();
            let second = resolve_bound(&source, &id, &limits, Some(&source_handle)).unwrap();
            assert!(Rc::ptr_eq(&first, &second));
            assert_eq!(
                body_count(&source, &id, &limits, Some(&source_handle)),
                Some(Some(0))
            );
        });
    }

    #[test]
    fn projection_cache_replays_rows_and_report_in_order() {
        let ir = crate::design_history::tests::design_only(
            vec![crate::design_history::tests::feature(
                1,
                "Native",
                crate::design_history::tests::native("test:native"),
            )],
            vec![],
            None,
        );
        let _session = Session::enter();
        let mut first_report = Report::default();
        let first = super::super::project(&ir, &mut first_report);
        let mut second_report = Report::default();
        let second = super::super::project(&ir, &mut second_report);
        assert_eq!(first, second);
        assert_eq!(
            format!("{:?}", first_report.losses()),
            format!("{:?}", second_report.losses())
        );
        with_document(&ir, "writer", || {
            let (_, binding) = active(&ir).unwrap();
            let cached = projection(&ir, &mut Report::default(), |_, _| {
                panic!("projection must be reused")
            });
            assert_eq!(cached, first);
            assert_eq!(binding.document, document(&ir).unwrap());
        });
    }
}
