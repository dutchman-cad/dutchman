export PATH=$HOME/.cargo/bin:$PATH
cargo fmt --all
cargo clippy --locked --workspace --all-targets -- -D warnings
echo CLIPPY_EXIT=$?
cargo test --locked -p dutchman -p dutchman-gui
echo TEST_EXIT=$?
