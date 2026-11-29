# Telemetry proposal

**Spec only; nothing here is built.** We propose daily counts to help prioritize conversion fixes. This is for review, not instructions for users.

## Consent and controls

We follow SolidCraft's consent model. On first start we show: **“Dutchman shares anonymous usage statistics to help improve conversions: formats and outcomes, never your designs.”** Buttons: **Settings** and **OK**. Nothing is counted, retained for later, or sent before OK. Settings opens Settings > Privacy; closing either window leaves the notice pending for next start. Turning sharing off dismisses it; explicitly enabling it counts as OK. Existing installations also need this consent. CLI-only users remain unconsented until they explicitly enable sharing through a future CLI privacy command; we never prompt inside scripts.

We provide Settings > Privacy > Share anonymous usage statistics, `DO_NOT_TRACK=1`, `DUTCHMAN_NO_TELEMETRY=1`, and organization policy `UsageStatistics: 0`. Environment switches also treat any nonempty value except `0` or `false` as off. Any off control wins, stops counting, deletes pending counts, and suppresses the notice. Policy cannot grant consent. Settings explains when the environment or organization controls the switch.

We found GUI preferences in eframe storage and a shared per-user config directory in `sync_state::config_dir`, but no organization policy reader. We propose administrator-owned JSON files: `%ProgramData%\Dutchman\policy.json` on Windows, `/Library/Application Support/Dutchman/policy.json` on macOS, and `/etc/dutchman/policy.json` on Linux/FreeBSD. The key is `{"UsageStatistics": 0}`; unreadable or malformed existing policy disables telemetry with a local explanation. This is distinct from the downloaded report-invitation policy.

Source builds never count or send. We gate telemetry at compile time using `option_env!("DUTCHMAN_RELEASE_BUILD") == Some("1")` plus release-profile gating, following the existing update gate. Only `.github/workflows/release-build.yml` sets that build environment value; a runtime variable cannot enable it. Building with `--release` alone is insufficient. We exclude telemetry transport and its endpoint from other builds.

## Exact report

The current UTC day's report is cumulative so far and is re-sent as work finishes: the first send of the day goes right after the first finished batch, then at most once every six hours (at most four per install per day). Earlier days get a final send at a later start. The local file keeps each day's counts until the day is over and a final send succeeds, or seven days pass. One logical conversion contributes once, including retries inside that conversion; Sync counts each regeneration. Export from Fusion counts the subsequent Dutchman conversion, not exporter activity. Onshape takes precedence over app/CLI when it is the conversion source. The SolidCraft plugin entry point is **n/a**.

This is a complete example, with illustrative versions and counts:

```json
{
  "v": 1,
  "install_id": "1b9d6bcd-bbfd-4b2d-9b5d-ab8dfbbd4bed",
  "day": "2026-11-20",
  "version": "0.5.0",
  "os": "linux",
  "arch": "x86_64",
  "modules": {"electronics": "0.1.0"},
  "solidcraft_version": "0.52.0",
  "counts": [
    {
      "format": "onshape",
      "entry_point": "onshape",
      "outcome": "partial",
      "conversions": 2,
      "loss_codes": {"dutchman/appearance.other": 2},
      "size_bytes": {"1MiB-10MiB": 2},
      "elapsed_ms": {"1s-10s": 2}
    }
  ]
}
```

We allow exactly these fields. `v` is integer 1; `install_id` is a random UUID string created only after consent, never derived from hardware, a machine, or an account. Reset ID replaces it and deletes pending local counts; already received reports expire normally. `day` is a UTC date string; `version`, `os`, and `arch` are release/platform strings. `modules` maps allowlisted installed module IDs to release-version strings, empty if none; `solidcraft_version` is the locally discovered release string or null. We never send executable paths or arbitrary module metadata.

`counts` is an array grouped by source format ID × entry point (`app`, `cli`, `sync`, `fusion_export`, `onshape`) × outcome (`full_history`, `partial`, `geometry_only`, `refused`, `failed`). Formats use our fixed format catalog, plus `unknown`; Onshape uses `onshape`. Full history means retained history, not a verification claim; partial includes incomplete output or history; geometry-only means output without retained history; refused means admission/policy stopped conversion; failed means no usable output after an attempted conversion. Refused/failed take precedence. We derive outcomes from final reports, not message text or exit code alone.

`conversions` is a nonnegative integer. `loss_codes` maps allowlisted, stable report codes from [JSON reports](json.md) to integer counts of conversions containing that code, once per conversion. Missing/unknown codes are omitted, never replaced with messages. The two bucket maps hold integer conversion counts, omitting empty buckets. Byte edges are 0, 1 MiB, 10 MiB, 100 MiB, 1 GiB, infinity; labels are `0-1MiB`, `1MiB-10MiB`, `10MiB-100MiB`, `100MiB-1GiB`, `1GiB+`. Millisecond edges are 0, 100, 1,000, 10,000, 60,000, 600,000, infinity; labels are `0-100ms`, `100ms-1s`, `1s-10s`, `10s-1m`, `1m-10m`, `10m+`. Lower edges are inclusive, upper edges exclusive. Unknown sizes/times are omitted; no exact measurements are kept.

We never send file names, paths, design contents, user or machine names (native files contain these), error text, Discord IDs, or IP addresses. Settings > Privacy would show the exact pending JSON.

## SolidCraft plugin

SolidCraft gives plugins no network. Our plugin sends nothing and does not hand telemetry to a helper or the host.

## Transport and storage

We propose HTTPS POST to `https://dutchmancad.xyz/telemetry/v1/report`, without cookies or credentials, served by a Cloudflare Worker deployed through the same reviewed configuration and secrets process as our other workers. We recommend **D1**, rather than Analytics Engine: one cumulative report per `(install_id, day)`, bounded retention, and SQL dashboard queries fit this small dataset better than sampled analytics. We target free-tier limits, set hard ingestion/query budgets, and drop traffic rather than enable paid overages. Zero cost is a capacity constraint, not unlimited service.

We retain raw reports for 30 days, with daily deletion; daily aggregates without install IDs remain. The Worker never reads or stores `CF-Connecting-IP`, other client address headers, or request headers/bodies in logs. We disable request tracing, Workers request logs, and Logpush for this endpoint. Cloudflare necessarily handles the connection's IP; we do not promise it never processes an address.

We validate the schema, reject unknown fields, limit bodies to 32 KiB, 256 grouped rows, 128 codes per row, and integer counts to 1,000,000. We validate UUIDs, release strings, enums, dates (today and the previous seven UTC days), and bucket totals. For each `(install_id, day)`, the latest cumulative report replaces the earlier one only if no count decreases, including conversions, loss codes, and bucket counts; missing previously stored counts count as zero. A lower count is rejected and the stored report kept: a light tamper/replay check, not proof of genuine use. Aggregates use the latest report once, never sum its replacements. The comparison and upsert must be atomic.

We cap each ID at 6 report requests per UTC day (four sends plus room for clock skew), including catch-up and failed attempts, and each edge location at 60 requests/minute before D1 writes, with global daily request/write/read budgets. Edge limits use location counters, not IPs, and may reject legitimate bursts. Junk IDs still pass syntax checks: we accept bounded fabricated counts as noise and label results unverified. At a cap we drop excess traffic; at the global budget or under flooding, ingestion pauses for the day. We do not enable paid overages, fingerprinting, or authentication. The app never retries harder.

Same-day sends cost at most four tiny requests per active install per day (six at the server cap). Cloudflare Workers free plan allows 100,000 requests/day; D1 free allows 100,000 rows written/day, 5 million rows read/day, and 5 GB storage (**free-plan limits as published at writing; recheck before building**). Each accepted report costs one request, one row write (upsert), and small reads. With no other usage, the request/write ceilings are about 16,666 daily active installs at the six-request cap or 25,000 at four sends/day; reserve headroom for rejections, catch-up, cleanup, queries, and other service usage.

Reports are about 1–4 KiB, and latest-replaces keeps one row per install per day. At 90 days that would take 2.30–9.22 GB at 25,000 daily active installs (the request ceiling at four sends/day), over D1's 5 GB, so we keep raw reports for **30 days**: 0.51–2.05 GB at 16,666 daily active installs and 0.77–3.07 GB at 25,000 (decimal GB, before indexes and database overhead). Daily aggregates without install IDs are kept indefinitely and are small. If storage still nears the limit, ingestion pauses for the day before D1 fills.

Every send has a five-second timeout. A timeout, rejection, or outage ends that attempt; we never block conversion, follow redirects, or retry immediately. Counts stay within the seven-day window for a later eligible send, with no separate outage queue.

## Scheduling and local state

One app-owned scheduler handles telemetry alongside the combined-updates engine. When a conversion batch or Sync regeneration batch finishes and work is idle, an idle trigger sends today's counts so far: right after the day's first finished batch, then at most once every six hours; it adds no timer. This captures short, single-visit sessions. The scheduler's daily pass and next start on a later day also send pending earlier days, one request per day, within the same six-hour spacing and the six-request daily cap. Earlier days remain pending up to seven days until a final send succeeds. We defer until conversion, Sync, diagnosis, and Fusion export work is idle; an activity reservation prevents a conversion starting during upload. `DUTCHMAN_UPDATE_CHECK=0` or disabling the combined automatic pass also stops uploads; we explain this in Privacy.

We never send on quit: closing never waits on the network, and the OS may kill the app at quit or shutdown.

App, CLI, Sync, Fusion conversion, and Onshape share consent and counters. Headless entry points only record after consent. Sync's background process sends under the same rules while it runs, so the tray app covers people who rarely open the main window; otherwise uploads require the app running. Sync shares the app's consent and local file. We use a locked, atomically replaced, owner-only `telemetry.json` in the existing per-user `dutchman` config directory: `%APPDATA%\dutchman`, `~/Library/Application Support/dutchman`, or `$XDG_CONFIG_HOME/dutchman` (fallback `~/.config/dutchman`). It holds schema version, consent/off state, random ID, day buckets in the exact shape above, and shared attempt times and daily request budget. No event log or source report is copied. We cap it at 256 KiB, dropping oldest days on overflow.

File locking and a shared send reservation allow only one process to send a given day at a time. Atomic attempt recording prevents restart storms, accepting a missed attempt after a crash. Current-day counts remain after success; only a successful final send after the day ends clears that day, without erasing concurrent counts. Failures retain counts until expiry; reset/off clears pending data across processes before another write.

## How we use counts

We add a private dashboard tab for maintainers and recommend a public scoreboard of formats used and success rates. We define success as usable output (full, partial, or geometry-only), showing those outcomes separately so geometry fallback cannot hide history gaps. We publish only daily aggregates, suppress cells below 10 conversions and complementary totals that could reveal them, and never expose IDs or raw reports. A weekly maintainer report ranks loss codes on refused/failed conversions by format, with affected conversion counts and denominators, feeding the fix queue. These voluntary counts are directional, not a census.

## Docs and release

Before activation we write `docs/privacy.md`, Dutchman's own exact-field and network inventory. Today that includes app update feeds/API/package metadata and downloads from GitHub; electronics module manifest/archive updates; daily report-policy refresh from `dutchmancad.xyz`; Fusion exporter manifest/downloads from GitHub; user-requested authenticated Onshape API access to `cad.onshape.com`; and SolidCraft release links/downloads (local version discovery itself is offline). We also inventory other explicit network actions, such as sharing and report submission, and add telemetry's endpoint, consent, storage, and switches. We document when each runs and how to stop it, distinguishing current behavior from the proposed combined scheduler.

**Changes a default: yes**, at activation after notice and OK; this spec changes no runtime default. Proposed activation changelog: “Share daily format and conversion outcome counts after accepting the first-start privacy notice. Review what we send or turn sharing off in Settings > Privacy.” No activation fragment or user-facing privacy page ships with this spec.

Proposed Discord announcement: “We’re proposing daily conversion statistics to help us fix the formats that need it most. Nothing is counted until you click OK. We’d send format and outcome counts, never designs, file names, or error text. You could review the exact report and turn sharing off in Settings > Privacy. We welcome feedback before we build it.”

## Questions for the owner

- **On after OK, or off until separately enabled?** We recommend on after OK, matching SolidCraft; Settings must offer an equally clear off choice.
- **Which release?** We recommend a future minor release, only after the combined scheduler, privacy controls, endpoint limits, and consent tests are complete. We choose no release number here.
- **Public page?** We recommend yes, with the suppression rules above and a clear voluntary-data label; keep raw reports private.
