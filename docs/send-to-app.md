# Send a SolidCraft design to Dutchman

In SolidCraft's desktop app, open **Insert → Files → Send to App**, choose **Add app…**, then
**Choose program…**. Set **Name** to Dutchman and **Program** to your installed
Dutchman desktop executable:

- Windows: `dutchman-gui.exe` in your Dutchman installation folder.
- macOS: `/Applications/Dutchman Convert.app/Contents/MacOS/Dutchman`.
- Linux: the installed `dutchman-gui` executable (use its full path).

In **Arguments**, enter these two lines (one argument per line):

```text
from-solidcraft
{file}
```

Choose **SolidCraft design (.sc)** under **Takes** and **Default format**, then **Add**. Open a design,
choose **Send to App**, and choose Dutchman. This requires SolidCraft's Send to App
host feature (RFC 0018); older hosts do not offer this menu.

Dutchman opens a centered modal with the app dimmed behind it. Close it with the title-bar ×,
**Close**, or Escape. **Source changed** shows the source save time and the recorded conversion
time; **Up to date** shows the conversion time. Dates use local time and a 24-hour clock.
The **Show source** link reveals the source file. Dutchman offers:

- **Update from source**: checks the source and uses the Sync engine to convert
  changed files with their recorded options. An unchanged file says **Up to date**.
- **Convert again with other options**: opens the conversion options with the source,
  output folder and original choices filled in.
- **Report a problem**: opens Dutchman's existing report flow. Private files stay
  local until you explicitly choose to share them privately.

The neighboring `<name>.link.json` identifies the source. SolidCraft sends a fresh
copy each time; Dutchman can also match the provenance digests inside that copy
against records in remembered output folders and folders known to
[Dutchman Sync](keep-up-to-date.md). New conversions remember their record locations
locally in `link-locations` under Dutchman’s configuration folder; the newest are read first,
and an entry is forgotten once its output is deleted from a folder that still exists (outputs on
a drive that is not plugged in are kept). For older
conversions, register the output folder in Sync. A missing or ambiguous record offers only Report
and says “This design wasn't made by Dutchman, or its link record is missing”.

The command line accepts the same handoff: `dutchman from-solidcraft file.sc`.
It starts the desktop app and prints no JSON. The desktop launcher accepts
`from-solidcraft file.sc` directly; a running desktop app receives the file.

Onshape sources show **Fetch again** instead of **Update from source**. This opens
the Onshape fetch flow, which estimates calls and asks for approval above the
threshold. Sync never fetches these sources automatically.
