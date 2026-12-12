# Shared assembly read cache

The read cache uses `Rc<Model>` because file resolution and its cache are single-threaded.
The existing slicing workers consume their own work; no cache is sent to workers.
Cache keys, configuration separation, failed-read entries, cycle/depth checks and
per-assembly file limits are unchanged. Only decoded models are cached: resolved trees
must still depend on the ancestors of each read.

## Callers and mutation

- `assembly::read`: owns a temporary cache and returns the public owned `Model`.
  It consumes a unique Rc without copying, or clones if another owner survives.
  The temporary cache is dropped before that conversion. No model mutation here.
- `solidworks::resolve`: passes the returned Rc directly into `LoadedPart` and
  `ExternalParts`. It inspects configuration identity and builds local component
  slices; it does not mutate the cached model. The former extra Rc wrapper is gone.
- `read_cached` configuration selection: `solidworks::select_configuration` used
  to mutate `ir` and `name`. It now constructs a selected model, cloning only the
  selected CADIR and retained metadata (configuration geometry stays Arc-shared),
  without copying the base CADIR it replaces. Missing selections share the base.
  Display mesh cleanup runs on newly decoded and newly selected models before caching.
- `read_cached` assembly resolution: writes only `assembly`, after resolving through
  `freecad::resolve`, `solidworks::resolve`, or `assembly::resolve`, all of which
  borrow the source. `Rc::make_mut` isolates that ancestor-dependent write from
  the decoded cache. This still copies a cached subassembly's CADIR: the public
  `Model` owns its CADIR and `Assembly.parts` owns models. Changing those public
  representations is outside this cache change. Noncached unique models move.

## Copies per assembly

Let R be the number of calls to read a SolidWorks file, D the number of distinct
files, and C the number of actual selected configuration entries first constructed.
These are reads across nested assemblies; repeated occurrences within one resolver
already share its `files` map. Counts below concern whole decoded model copies in
`read_cached`, excluding existing component slicing and writer work.

Before: a new unconfigured file incurred two model clones (base insertion and
selected-key insertion, even when the keys were equal). A cache hit incurred one.
A new configuration additionally cloned its cached base and cloned its selected
model for insertion, as well as cloning the selected CADIR. Thus repeated reads
added O(R) whole-model copies.

After: zero whole-model copies for decoded cache hits or inserts. Each of C actual
configuration selections clones its selected CADIR once and metadata, never the
replaced base CADIR. Unavailable configuration aliases share the base Rc. Each
resolved cached subassembly still needs one whole-model copy for its owned tree;
leaf reads need none. The D decoded base models remain shared until cache drop.
The public root result consumes its Rc when unique. Existing owned output slices
are unchanged, so this does not eliminate all assembly memory growth.

## Verification

Added unit tests for pointer identity on repeated reads, one decode per cache key,
copy-on-write isolation, and real configuration selection preserving the base
cache and sharing repeated selected reads. The configuration test reuses the
existing synthetic SolidWorks cube fixture; the other tests construct empty CADIR
in memory. No new native fixtures.

Cargo tests and compilation must run in CI: this brief allows only cargo fmt here.
Suggested targeted checks: `cargo test -p dutchman-core cached` and
`cargo test -p dutchman-core assembly::solidworks::tests`.
