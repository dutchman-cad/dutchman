Done: accept a successful ci-result from any ci.yml run with the exact release head_sha, including merge_group, main pushes and tags. Preserve polling and timeout when results are pending; report every terminal run's event, ID, URL and conclusion when none passed.
Done: fake API coverage for all five requested scenarios; verify the runs API has no event restriction.
Done: update docs/releasing.md. No existing #1001 changelog fragment was found, so none was added.

Checks passed:
python3 -m unittest discover -s scripts/tests -p "test_require_green_ci.py"
Ran 9 tests in 0.003s
OK

python3 -m unittest discover -s scripts/tests -p "test_ci_result.py"
Ran 20 tests in 1.468s
OK

git diff --check: passed.

No requested checks remain. Live GitHub integration was not run; tests use the existing fake API style. No cargo, gh, git staging, commits or pushes were run. Changes remain uncommitted.
