The CSV golden covers three synthetic conversion reports authored in
`../all/batch_report.rs`: full history, partial history, and failure. No native
files or third-party content are used. The test checks and removes only the
build identity line; CSV record endings and quoted multiline cells remain exact.

Regenerate by running the test (through the lane gate or CI on managed lanes):

```sh
DUTCHMAN_UPDATE_GOLDEN=1 cargo test -p dutchman --test all batch_report:: three_synthetic_reports_match_csv_golden
```

Review the CSV diff before accepting a refresh. Ordinary runs compare without
writing. No production output changes are intended.
