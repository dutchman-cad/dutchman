//! Hidden state is unique to each child; visible design and output paths stay neutral.
use std::path::PathBuf;

pub struct State(tempfile::TempDir, tempfile::TempDir);

impl State {
    pub fn new() -> Self {
        // Keep lane scratch in the checkout, including on shared build workers.
        let scratch = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.lane");
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::create_dir_all("/tmp/demo").unwrap();
        Self(
            tempfile::tempdir_in(scratch).unwrap(),
            tempfile::Builder::new()
                .prefix("screenshot-")
                .tempdir_in("/tmp/demo")
                .unwrap(),
        )
    }

    pub fn env(&self) -> Vec<(&'static str, PathBuf)> {
        let root = self.0.path();
        [
            ("HOME", PathBuf::from("/tmp/demo")),
            ("DUTCHMAN_SCREENSHOT_DEMO", self.1.path().to_path_buf()),
            ("XDG_CONFIG_HOME", root.join("config")),
            ("XDG_DATA_HOME", root.join("data")),
            ("XDG_STATE_HOME", root.join("state")),
            ("XDG_CACHE_HOME", root.join("cache")),
            ("LOCALAPPDATA", root.join("local")),
            ("APPDATA", root.join("roaming")),
            ("DUTCHMAN_USER_DIR", root.join("user")),
            ("DUTCHMAN_SYNC_STATE", root.join("sync-state.json")),
        ]
        .into_iter()
        .collect()
    }
}

/// All visible fixture paths are neutral, even when screenshots run in parallel.
pub fn demo() -> PathBuf {
    std::env::var_os("DUTCHMAN_SCREENSHOT_DEMO")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/demo"))
}
