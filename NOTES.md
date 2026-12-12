# Default SolidCraft 0.60 integration

- Prepared the three-way merge with origin/main as unstaged file contents. Git could not record merge metadata because the shared Git directory is read-only.
- Retained the 0.60 default, 0.62 newest known release, all existing writer gates, and the 0.18.2 floor.
- Retained both CLI test modules and fixed minor-version shortcut normalization and updater expectations.
- Runtime tests remain for CI; local runtime tests are prohibited by the lane brief.
