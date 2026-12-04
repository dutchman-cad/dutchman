export PATH=$HOME/.cargo/bin:$PATH
cargo clippy --locked -j 4 --workspace --all-targets -- -D warnings 2>&1 | grep -E "^(error|warning)|-->" | head -40
echo "EXIT_CLIPPY=${PIPESTATUS[0]}"
