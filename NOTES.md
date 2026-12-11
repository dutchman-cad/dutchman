Windows update hang review

- Package HTTP: DNS, connect, stalled reads and writes already have timeouts, and metadata has a total deadline. A package peer dripping bytes could run forever. Added a 30-minute total deadline, shared across redirects. Existing synthetic stalled/silent/refused/truncated network tests remain; added a dripping-body deadline test.
- Download, SHA-256 and ZIP preparation: already on the windows-download worker, not the UI thread. There was no periodic progress. Added a three-second heartbeat naming the download or verification/preparation stage with elapsed time. Closing the app during download remains the cancellation path; failure retains retry/manual download actions.
- Portable replacement: already stages on the same volume, renames aside once and rolls back on error; no locked-file retry loop. Added a Windows-only synthetic deny-delete-sharing test that checks prompt failure and restoration after the first program was renamed. Existing running-image test needs a packaged archive; the new lock test does not.
- MSI identity detection: PowerShell output() had no deadline and could block install detection. Reused the bounded subprocess runner with a two-second deadline and bounded captured output. Failure falls back to other install identification/manual download.
- MSI helper: already waits at most 120 seconds for the parent and 15 minutes for msiexec, without requesting elevation via RunAs. Replaced the silent installer wait with three-second log heartbeats; the deadline includes any installer permission prompt. Timeout explains dismissal and retry. Startup consumes failure results and points to the retained log.
- Scoop helper: parent exit and worker already bounded at 120 seconds and 15 minutes, respectively; command output goes to its log and failed startup offers the command fallback. ZIP restart helper already bounds parent exit at 120 seconds.

Limits requiring follow-up

OS filesystem calls (write, hash read, rename, rollback) and CreateProcess itself cannot be safely interrupted by these Rust worker threads. No claim of a hard timeout on stalled storage drivers is made. A helper process with transactional recovery would be needed for that guarantee. MSI/Scoop detached helpers report to logs after the UI exits; Scoop has no periodic heartbeat when its child is silent. No real UAC, Windows Installer, or Windows lock execution was possible on this Linux lane. This does not establish the cause of the member's older-version hang without logs.

Validation

cargo fmt --all completed; git diff --check passed. Targeted Rust tests were submitted through buildq, which refused public-code testing under its CI policy. Rust tests and Windows helper execution remain for GitHub CI. No local cargo compilation on fleet.
