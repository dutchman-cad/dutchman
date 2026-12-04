export PATH=$HOME/.cargo/bin:$PATH
export TMPDIR="$PWD/.lane"
cargo fmt --all
cargo clippy --locked -j 4 -p dutchman-solidcraft -p dutchman --all-targets -- -D warnings
echo EXIT_CLIPPY=$?
cargo test --locked -j 4 --no-fail-fast -p dutchman-solidcraft 2>&1 | tee .lane/test.log
echo EXIT_TEST=${PIPESTATUS[0]}
rg -n -A 5 'panicked at|^failures:|^    [A-Za-z_].*' .lane/test.log
