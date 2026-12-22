//! Synthetic batch interruption at a controlled pending-write boundary.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use std::io::{Read as _, Write as _};

fn options() -> ConvertOptions {
    ConvertOptions {
        preset: crate::choices::Preset::Fast,
        no_verify: true,
        no_memory_check: true,
        ..Default::default()
    }
}

fn settings(root: &Path, journal: bool) -> Settings {
    Settings {
        jobs: NonZeroUsize::new(1),
        journal: journal.then(|| root.join("journal.jsonl")),
        ..Default::default()
    }
}

#[test]
fn interrupted_batch_child() {
    let Some(root) = std::env::var_os("DUTCHMAN_BATCH_INTERRUPT_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    crate::share_scratch::install_handler().unwrap();
    let journal = std::env::var_os("DUTCHMAN_BATCH_JOURNAL").is_some();
    convert_all_with_progress(
        &[root.join("inputs")],
        &root.join("out"),
        &options(),
        &settings(&root, journal),
        &|input, _| {
            if input.file_stem().is_some_and(|name| name == "b") {
                // Pause inside the same atomic writer used for designs, after the
                // first job (including its journal record) has completed.
                let _ = dutchman_core::safe_output::write_with(
                    &root.join("out/b.sc"),
                    false,
                    |file| {
                        file.write_all(b"unfinished design")?;
                        std::fs::write(root.join("ready"), b"ready")?;
                        loop {
                            std::thread::park();
                        }
                    },
                );
            }
        },
    )
    .unwrap();
}

#[test]
fn interrupted_batch_preserves_outputs_and_resumes() {
    for signal in ["-INT", "-TERM"] {
        for journal in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let inputs = root.path().join("inputs");
            let out = root.path().join("out");
            std::fs::create_dir(&inputs).unwrap();
            let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
            for name in ["a.f3d", "b.f3d"] {
                std::fs::copy(&fixture, inputs.join(name)).unwrap();
            }
            let mut command = dutchman_core::background_command(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "batch::interrupt_resume_tests::interrupted_batch_child",
                ])
                .env("DUTCHMAN_BATCH_INTERRUPT_ROOT", root.path());
            if journal {
                command.env("DUTCHMAN_BATCH_JOURNAL", "1");
            } else {
                command.env_remove("DUTCHMAN_BATCH_JOURNAL");
            }
            let mut child = command.spawn().unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while !root.path().join("ready").exists() {
                if std::time::Instant::now() >= deadline || child.try_wait().unwrap().is_some() {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("batch did not reach the pending second write");
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let finished = std::fs::read(out.join("a.sc")).unwrap();
            let mut design = zip::ZipArchive::new(std::io::Cursor::new(&finished)).unwrap();
            assert!(!design.is_empty());
            for index in 0..design.len() {
                design
                    .by_index(index)
                    .unwrap()
                    .read_to_end(&mut Vec::new())
                    .unwrap();
            }
            assert!(dutchman_core::background_command("kill")
                .args([signal, &child.id().to_string()])
                .status()
                .unwrap()
                .success());
            assert_eq!(child.wait().unwrap().code(), Some(130));
            assert_eq!(std::fs::read(out.join("a.sc")).unwrap(), finished);
            assert!(!out.join("b.sc").exists());
            if journal {
                let path = root.path().join("journal.jsonl");
                let text = std::fs::read_to_string(&path).unwrap();
                let entries: Vec<Value> = text
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0]["report"]["ok"], true);
                // Also model a signal interrupting the next journal append.
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(path)
                    .unwrap()
                    .write_all(b"{\"unfinished\":")
                    .unwrap();
            }
            let result = convert_all(
                std::slice::from_ref(&inputs),
                &out,
                &options(),
                &settings(root.path(), journal),
            )
            .unwrap();
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(result["resumed"], usize::from(journal));
            assert!(out.join("b.sc").is_file());
            assert_eq!(out.join("a-2.sc").exists(), !journal);
            assert_eq!(std::fs::read(out.join("a.sc")).unwrap(), finished);
            if journal {
                let again =
                    convert_all(&[inputs], &out, &options(), &settings(root.path(), true)).unwrap();
                assert_eq!(again["resumed"], 2, "{again}");
                assert!(!out.join("b-2.sc").exists());
            }
        }
    }
}
