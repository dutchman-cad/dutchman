Done: inspected existing axis mapping; no geometry change needed on available evidence (prior lane recorded the revolve already rebuilding).
Done: synthetic resolved/unresolved axis regression, Fusion documentation, changelog, and draft body.
Historical counts only: 22 rebuilt, 58 blocked; prior lane's corrected first stop was a loft.
Pending: fresh aurora counts-only CADIR measurement, queued job 1796266364.835420-8b51c3af; private inputs stay on aurora.
If still absent, cadmpeg needs model.features[].definition.value.value.construction kind=resolved with value.axis.origin and value.axis.direction in model coordinates, plus the retained profile/extent; no guessing from native references.
Passed: git diff --check; python3 scripts/changelog.py check.
Pending: focused history revolve_axis tests; formatting, clippy and remaining CI checks (format job cancelled to free queue space).
Blocked: fresh private confirmation of row 15's current axis state until aurora runs the queued probe; no claim that CADIR lacks it.
