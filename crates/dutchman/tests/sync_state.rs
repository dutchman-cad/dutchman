use dutchman::sync_state::{self, Folder, State, FILE_NAME};

#[test]
fn rollout_before_state_io() {
    let temp = tempfile::tempdir().unwrap();
    for enabled in [false, true] {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "state_child", "--nocapture"])
            .env("SYNC_STATE_TEST_ROOT", temp.path())
            .env("DUTCHMAN_FEATURE_SYNC", if enabled { "1" } else { "0" })
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[test]
fn state_child() {
    let Some(root) = std::env::var_os("SYNC_STATE_TEST_ROOT") else {
        return;
    };
    let root = std::path::PathBuf::from(root);
    let file = root.join("new").join(FILE_NAME);
    let existing = root.join("existing.json");
    std::fs::write(&existing, b"leave this untouched").unwrap();
    let mut state = State::default();
    state.folders.push(Folder::new(root.join("output")));
    if dutchman::features::Settings::load().sync {
        sync_state::write_to(&file, &state).unwrap();
        assert_eq!(sync_state::load(&file), state);
        sync_state::update_at(&file, |s| s.paused = true).unwrap();
        assert!(sync_state::read_from(&file).paused);
    } else {
        assert_eq!(sync_state::load(&existing), State::default());
        assert_eq!(sync_state::read_from(&file), State::default());
        assert!(sync_state::write_to(&file, &state).is_err());
        assert!(sync_state::write_to(&existing, &state).is_err());
        assert!(sync_state::update_at(&existing, |_| panic!("disabled callback")).is_err());
        assert!(sync_state::update_at(&file, |_| panic!("disabled callback")).is_err());
        assert!(!file.parent().unwrap().exists());
        assert_eq!(std::fs::read(&existing).unwrap(), b"leave this untouched");
    }
}
