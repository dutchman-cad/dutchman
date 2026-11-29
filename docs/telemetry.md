# Telemetry proposal

**Spec only; nothing here is built.** We propose daily counts to help prioritize conversion fixes. This is for review, not instructions for users.

## Consent and controls

We follow SolidCraft's consent model. On first start we show: **“Dutchman shares anonymous usage statistics to help improve conversions: formats and outcomes, never your designs.”** Buttons: **Settings** and **OK**. Nothing is counted, retained for later, or sent before OK. Settings opens Settings > Privacy; closing either window leaves the notice pending for next start. Turning sharing off dismisses it; explicitly enabling it counts as OK. Existing installations also need this consent. CLI-only users remain unconsented until they explicitly enable sharing through a future CLI privacy command; we never prompt inside scripts.

We provide Settings > Privacy > Share anonymous usage statistics, `DO_NOT_TRACK=1`, `DUTCHMAN_NO_TELEMETRY=1`, and organization policy `UsageStatistics: 0`. Environment switches also treat any nonempty value except `0` or `false` as off. Any off control wins, stops counting, deletes pending counts, and suppresses the notice. Policy cannot grant consent. Settings explains when the environment or organization controls the switch.

We found GUI preferences in eframe storage and a shared per-user config directory in `sync_state::config_dir`, but no organization policy reader. We propose administrator-owned JSON files: `%ProgramData%\Dutchman\policy.json` on Windows, `/Library/Application Support/Dutchman/policy.json` on macOS, and `/etc/dutchman/policy.json` on Linux/FreeBSD. The key is `{"UsageStatistics": 0}`; unreadable or malformed existing policy disables telemetry with a local explanation. This is distinct from the downloaded report-invitation policy.

Source builds never count or send. We gate telemetry at compile time using `option_env!("DUTCHMAN_RELEASE_BUILD") == Some("1")` plus release-profile gating, following the existing update gate. Only `.github/workflows/release-build.yml` sets that build environment value; a runtime variable cannot enable it. Building with `--release` alone is insufficient. We exclude telemetry transport and its endpoint from other builds.

## Exact report

We send at most one report per UTC day of use, for the preceding completed day. One logical conversion contributes once, including retries inside that conversion; Sync counts each regeneration. Export from Fusion counts the subsequent Dutchman conversion, not exporter activity. Onshape takes precedence over app/CLI when it is the conversion source. The SolidCraft plugin entry point is **n/a**.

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

We propose HTTPS POST to `https://dutchmancad.xyz/telemetry/v1/report`, without cookies or credentials, served by a Cloudflare Worker deployed through the same reviewed configuration and secrets process as our other workers. We recommend **D1**, rather than Analytics Engine: exact deduplication by `(install_id, day)`, bounded retention, and SQL dashboard queries fit this small dataset better than sampled analytics. We target free-tier limits, set hard ingestion/query budgets, and drop traffic rather than enable paid overages. Zero cost is a capacity constraint, not unlimited service.

We retain raw reports for 90 days, with daily deletion; daily aggregates without install IDs remain. The Worker never reads or stores `CF-Connecting-IP`, other client address headers, or request headers/bodies in logs. We disable request tracing, Workers request logs, and Logpush for this endpoint. Cloudflare necessarily handles the connection's IP; we do not promise it never processes an address.

We validate the schema, reject unknown fields, limit bodies to 32 KiB, 256 grouped rows, 128 codes per row, and integer counts to 1,000,000. We validate UUIDs, release strings, enums, dates (previous seven UTC days only), and bucket totals. We accept the first report per ID/day and discard replays without adding totals. We limit each ID to eight requests/day and each edge location to 60 requests/minute before D1 writes, with a global daily write budget. Edge limits use location counters, not IPs, and may reject legitimate bursts. Junk IDs still pass syntax checks: we accept bounded fabricated counts as noise, label results unverified, and drop excess traffic. Under flooding we disable ingestion; we do not add fingerprinting or authentication.

A timeout (five seconds), rejection, or outage drops that report. We never block conversion, follow redirects, retry immediately, or accumulate outage backlogs.

## Scheduling and local state

We attach upload eligibility to the combined-updates engine's daily pass within its one app-owned scheduler, not a new timer. Its hourly wakeups do not imply hourly telemetry. We defer until all conversion, Sync, diagnosis, and Fusion export work is idle; an activity reservation prevents a conversion starting during upload. `DUTCHMAN_UPDATE_CHECK=0` or disabling the combined automatic pass also stops uploads; we explain this in Privacy. Counts expire after seven days even when uploads are disabled.

App, CLI, Sync, Fusion conversion, and Onshape share consent and counters. Headless entry points only record after consent; without the app running, nothing uploads. We use a locked, atomically replaced, owner-only `telemetry.json` in the existing per-user `dutchman` config directory: `%APPDATA%\dutchman`, `~/Library/Application Support/dutchman`, or `$XDG_CONFIG_HOME/dutchman` (fallback `~/.config/dutchman`). It holds schema version, consent/off state, random ID, day buckets in the exact shape above, and last attempted send day. No event log or source report is copied. We cap it at 256 KiB, dropping oldest days on overflow. We clear a sent day's snapshot after success; on failure we drop it too. Current-day counts remain. Atomic attempt recording prevents restart storms, accepting loss after a crash. Reset/off clears pending data across processes before another write.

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
