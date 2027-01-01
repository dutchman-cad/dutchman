# Privacy and network traffic

Converting and checking your files makes no network connections. This page lists every
network request Dutchman makes, when it runs, and how to stop it.

Everything below happens only in the desktop app or Dutchman Sync, except the commands you
run yourself (the Onshape fetch, link downloads, and report sends start only when you ask).
The command line never sends anything. Builds you compile from source never check for
updates and never count or send usage statistics.

## Usage statistics

The usage statistics are **off unless you turn them on**. The first time the desktop app
starts, it asks:

> Dutchman can send daily counts of your conversions, so we can see which formats need
> fixing. A count is a format, an outcome, and a rough size and time. Dutchman never sends
> your files, file names, paths, or design content. Nothing is sent unless you say yes, and
> you can turn it off at any time in Settings > Privacy.

**Send daily conversion counts** turns sharing on, **No thanks** keeps it off for good, and
**Settings** opens **Settings > Privacy**. Nothing is counted or sent before you say yes.
Closing the notice with its X counts as **No thanks**. Choosing Settings leaves the question for the next start. Everyone who
used Dutchman before this feature is asked too. The command line and scripts never ask: with
no answer, nothing is counted.

**What is sent.** One report per UTC day, as counts only. This is every field, and there are no others:

| Field | Meaning |
| --- | --- |
| `v`, `day` | Report version (1) and the UTC date. |
| `install_id` | A random UUID made after you say yes. It is not derived from your machine, name, or account. **Reset ID** replaces it and deletes counts not sent yet. |
| `version`, `os`, `arch` | Dutchman's release version, operating system and CPU family. |
| `modules` | Installed module IDs with their versions (today: `electronics`), or empty. |
| `solidcraft_version` | The SolidCraft release Dutchman found on this machine, or `null`. |
| `counts` | Rows by source format, entry point (`app`, `cli`, `sync`, `fusion_export`, `onshape`) and outcome (`full_history`, `partial`, `geometry_only`, `refused`, `failed`): the number of conversions, how many contained each [loss code](json.md), and how many fell in each file-size and conversion-time range. |

Sizes and times are ranges (for example `1MiB-10MiB` and `1s-10s`), never exact values. File
names, paths, design contents, user and machine names, error text, and IP addresses are never
in a report. Settings > Privacy > **Show the pending report** shows the exact JSON, one text
per day, that would be sent next. A send posts that same text.

Here is a complete report, with illustrative numbers:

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

**When it is sent.** Right after the day's first finished conversion batch, once the app is
idle; then at most once every six hours, with at most six requests a day in all. The app sends
a day's final counts at a later start, one request per earlier day, for up to seven days. It
never sends while a conversion, diagnosis, Fusion export, or Sync run is working, never when
Dutchman quits, never retries at once, and gives up on a request after five seconds. A failed
send keeps the counts for a later one. Dutchman Sync sends under the same rules while it runs,
using the same consent and the same local file.

**Where it goes.** An HTTPS POST to `dutchmancad.xyz/telemetry/v1/report`, Dutchman's
own service on Cloudflare, with no cookies and no credentials. If the service cannot be reached
or does not accept the report, nothing is shown, nothing is retried at once, and the counts wait
for a later send (for up to seven days). The server keeps the latest report for each ID and day for 30
days, then only daily totals without IDs. It does not store client IP addresses; the
connection itself necessarily passes through Cloudflare.

**Where it is kept.** `telemetry.json` in Dutchman's per-user folder: `%APPDATA%\dutchman` on
Windows, `~/Library/Application Support/dutchman` on macOS, `$XDG_CONFIG_HOME/dutchman` (or
`~/.config/dutchman`) on Linux. It holds your choice, the ID, the pending daily counts, and the
time of the last attempts, and is capped at 256 KiB.

**How to stop it.** Any one of these wins over your choice, stops counting, deletes the
pending counts and hides the first-start notice. Settings > Privacy says which one applies.

- Turn off **Settings > Privacy > Send daily conversion counts**. This stops sending at once
  and deletes the counts not sent yet.
- Set `DO_NOT_TRACK=1` or `DUTCHMAN_NO_TELEMETRY=1`. Any value except empty, `0`, or `false`
  turns it off.
- An administrator's policy file with `{"UsageStatistics": 0}`: `%ProgramData%\Dutchman\policy.json`
  on Windows, `/Library/Application Support/Dutchman/policy.json` on macOS,
  `/etc/dutchman/policy.json` on Linux. A policy cannot turn sharing on, and a policy file that
  cannot be read turns it off.
- `DUTCHMAN_UPDATE_CHECK=0` or turning off **Check for updates automatically** stops the
  sending (counting continues locally until you turn sharing off).

## Everything Dutchman sends or fetches

| What | Where | When it runs | How to stop it |
| --- | --- | --- | --- |
| App update check | `github.com/dutchman-cad/dutchman` releases feed; the GitHub API only if the feed fails; Homebrew and Scoop package files on `raw.githubusercontent.com` | At start and every hour while the app is open, and on **Check now** | `DUTCHMAN_UPDATE_CHECK=0`; turn off **Check for updates automatically**. [Details](desktop.md#what-the-update-check-sends) |
| App update download | The release's package and checksum on GitHub | Only when you choose **Install** or **Update now** | Do not choose it |
| Electronics module updates | The module's release manifest and archive on GitHub | Once per start with automatic checks on, and on **Check for update** in Settings | `DUTCHMAN_UPDATE_CHECK=0`; turn off automatic checks |
| Community module list | `raw.githubusercontent.com/dutchman-cad/modules`; a module's release file on `github.com` (and the GitHub hosts it redirects to) | Only when you run `dutchman module list` or `dutchman module install`, or open Settings > Community modules or press a button in it; the list is fetched, and a module's file only for a module you chose to install and agreed to in the question | Do not run those commands or open that section; `DUTCHMAN_NO_DOWNLOADS=1` stops them |
| Report-policy refresh | `https://dutchmancad.xyz/report-policy.json` (the invite link and report limits; the request says nothing about your files) | At most once a day, where update checks run | `DUTCHMAN_UPDATE_CHECK=0`; turn off automatic checks |
| CAD Lifeboat | Its releases on GitHub | The update check runs with the app's own, and only if CAD Lifeboat is installed; a download only when you choose to install or update it | `DUTCHMAN_UPDATE_CHECK=0`; turn off automatic checks; do not choose it |
| Export add-ins | The add-in's release on GitHub, with its manifest | Only when you choose to install, update, or repair an add-in, or check it for updates | Do not choose it |
| Fusion and Google Drive share links | The Autodesk or Google HTTPS hosts the link names | As soon as you add the link | Do not add links |
| Other download links | The GitHub or other supported host the link names | The file's size as soon as you add the link; the file only after you agree | Do not add links |
| Onshape | `cad.onshape.com`, with your own Onshape sign-in | When you test or save API keys, open the Onshape window with an account connected, or fetch a document | Do not fetch; disconnect your account in the Onshape window |
| SolidCraft | The SolidCraft release links; finding a local SolidCraft is offline | A link opens only when you click it | Do not click it |
| Report sending | Dutchman's report inbox, or Discord or GitHub in your browser | Only after you review a report and choose **Send** | Do not send |
| Usage statistics | `dutchmancad.xyz/telemetry/v1/report` | Only if you said yes, as described above | See [How to stop it](#usage-statistics) |

Links Dutchman only opens (Download, Donate, Discord) open in your default browser, under
that browser's privacy settings. Package managers you start from Dutchman (Homebrew or Scoop
updates) contact their own sources under their own settings.

No request carries your file names, paths, or contents, except a report or file you choose to
send yourself. Update and policy requests carry no cookies, identifiers, or usage data;
GitHub and Cloudflare see the connecting IP address and ordinary HTTPS request details.
