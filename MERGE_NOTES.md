# Merge notes (origin/main into lane/version-skew-notice)

- crates/dutchman-gui/tests/ui.rs (2 hunks): kept this branch's versions derived from NEWEST_SOLIDCRAFT and the range notice text; main's hard-coded 0.67.0 and old notice wording dropped.
- crates/dutchman-solidcraft/src/verify.rs: kept derived `newer` row and added main's 0.66.0/0.66.1/0.66.9 "current" rows.
- crates/dutchman/src/json.rs (5 hunks): kept derived newer/known_newest/old notices; added main's 0.66.0 "current" row.
- docs/guide.md: kept main's work-limit paragraphs and this branch's range advisory paragraph; main's "newest known release is 0.66" line already in the merged text.
