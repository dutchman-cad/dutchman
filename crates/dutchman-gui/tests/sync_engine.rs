//! Rollout guard is checked before invoking the engine factory.
#![allow(clippy::unwrap_used)]

mod sync_helper {
    mod engine {
        #[test]
        fn disabled_engine_never_constructs() {
            if std::env::var_os("SYNC_OFF_CHILD").is_none() {
                assert!(std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "sync_helper::engine::disabled_engine_never_constructs"
                    ])
                    .env("SYNC_OFF_CHILD", "1")
                    .env_remove("DUTCHMAN_FEATURE_SYNC")
                    .status()
                    .unwrap()
                    .success());
                return;
            }
            assert!(dutchman_gui::sync_helper::engine::Supervisor::load(|| {
                panic!("disabled rollout constructed the engine")
            })
            .is_none());
        }
    }
}
