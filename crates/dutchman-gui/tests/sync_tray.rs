//! Entry points stay inert before rollout, including direct calls by another GUI component.
#![allow(clippy::unwrap_used)]
use dutchman_gui::sync_helper::{app, instance, tray};

#[test]
fn disabled_entry_points_do_nothing() {
    if std::env::var_os("TRAY_OFF_CHILD").is_none() {
        assert!(std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "disabled_entry_points_do_nothing"])
            .env("TRAY_OFF_CHILD", "1")
            .env_remove("DUTCHMAN_FEATURE_SYNC")
            .status()
            .unwrap()
            .success());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let profile = dir.path().join("must-not-exist");
    assert!(instance::launch(&profile).is_err());
    assert!(!profile.exists());
    let (messages, _) = std::sync::mpsc::channel();
    tray::run(messages, |_| panic!("constructed disabled tray")).unwrap();
    app::run_tray(false).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_dutchman-sync"))
        .arg("--help")
        .env_remove("DUTCHMAN_FEATURE_SYNC")
        .env("XDG_CONFIG_HOME", &profile)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "Dutchman Sync is not enabled."
    );
    assert!(!profile.exists());
}
