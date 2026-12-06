# SolidCraft 0.57 validation

CLI: `/home/ray/builds/solidcraft-releases/0.57.0/solidcraft-0.57.0-linux-x86_64/bin/solidcraft-cli`

The support-window helper could not resolve GitHub (DNS unavailable). The existing lower window bound and 0.18.2 floor are retained. README version prose is not generated; generated tables are unchanged.

- `cargo test --locked -p dutchman-solidcraft --lib --test history --test assembly`: exit 0. Log: `.lane/solidcraft.log`.
- `cargo test --locked -p dutchman --test cli --test doctor --test readme`: exit 0. Log: `.lane/cli.log`.
- `cargo clippy --locked -p dutchman-solidcraft -p dutchman --all-targets -- -D warnings`: exit 0. Log: `.lane/clippy.log`.
- `cargo fmt --all --check`: exit 1. Log: `.lane/fmt.log`.

```text
Diff in /var/mnt/inland/builds/buildq-workers/dutchman/sc057-94680add/crates/dutchman-solidcraft/tests/assembly.rs:285:
     assembly.placements[1].part = 1;
     for target in [
         "0.29.0", "0.30.0", "0.40.0", "0.41.0", "0.42.0", "0.43.0", "0.44.0", "0.45.0", "0.46.0",
-        "0.47.0", "0.48.0", "0.49.0", "0.50.0", "0.51.0", "0.53.0", "0.54.0", "0.55.0", "0.56.0", "0.57.0",
+        "0.47.0", "0.48.0", "0.49.0", "0.50.0", "0.51.0", "0.53.0", "0.54.0", "0.55.0", "0.56.0",
+        "0.57.0",
     ] {
         let mut report = Report::default();
         let mut bytes = Vec::new();
```

- `python3 scripts/check-version-gates.py --base HEAD`: exit 1. Log: `.lane/version-gates.log`.

```text
fatal: not a git repository (or any parent up to mount point /var/mnt)
Stopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).
version gates: Command '['git', '-C', '/var/mnt/inland/builds/buildq-workers/dutchman/sc057-94680add', 'ls-tree', '-r', '--name-only', 'HEAD', '--', 'crates/dutchman-solidcraft', 'scripts/version-gates-allowed.txt']' returned non-zero exit status 128.
```

- `python3 scripts/check-test-accept.py`: exit 0. Log: `.lane/test-accept.log`.
- `python3 scripts/changelog.py check`: exit 0. Log: `.lane/changelog.log`.

The corrected batched buildq job completed with exit 0 after 1,528 seconds. Its wrapper records each check separately, so the formatting and version-gate failures above are not hidden by that overall exit code. The initial dispatch exited 127 before any check because the ignored `.lane/checks.sh` was absent from the remote snapshot; the corrected batch embedded the script.

SolidCraft results: 590 library tests, 65 assembly tests, and 599 history tests passed (1,254 total). CLI/doctor/README results: 101, 2, and 3 tests passed (106 total); one CLI test was ignored. Failing test names: none. No 0.57 test regression was observed, so no 0.56 comparison was needed. No tests or writer checks were weakened.

The only formatting difference was the assembly target-list line wrap. Applied exactly the correction printed by `cargo fmt --all --check`. A local `rustfmt --check --edition 2021 crates/dutchman-solidcraft/tests/assembly.rs` attempt exited 127 because rustfmt is not on PATH; formatting rerun remains for CI. No behavior changed after the passing tests.

The local `python3 scripts/check-version-gates.py --base HEAD` retry exited 1 because GitHub DNS resolution failed. The live `scripts/solidcraft-window.sh --print` also exited 1 for DNS resolution. These checks remain to run with network access. GUI tests were updated but not run in the requested batch; CI should run them.

`git diff --check` passed (exit 0) after the formatting correction.
