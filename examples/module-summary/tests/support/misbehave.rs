//! Test-only: a program that misbehaves as a Dutchman module, in the way its file name says.
//!
//! The tests copy this program to `dutchman-<mode>` (for example `dutchman-hang`) and run it
//! through Dutchman's module runner. The file name is the mode, so tests running side by side
//! never share a setting. It is not an example to copy: see `src/main.rs` for that.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

fn main() {
    let exe = std::env::current_exe().unwrap();
    let stem = exe.file_stem().unwrap().to_string_lossy().into_owned();
    let mode = stem.strip_prefix("dutchman-").unwrap().to_owned();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("info") => info(&mode),
        Some("write") => write(&mode, Path::new(&args[1]), Path::new(&args[3])),
        Some("linger") => std::thread::sleep(Duration::from_secs(20)),
        _ => std::process::exit(2),
    }
}

fn info(mode: &str) {
    let schema = if mode == "info-schema" {
        "dutchman.module-info/2"
    } else {
        "dutchman.module-info/1"
    };
    let name = if mode == "info-name" {
        "someone-else"
    } else {
        mode
    };
    let interface = if mode == "info-interface" { 2 } else { 1 };
    println!(
        "{}",
        json!({"schema": schema, "name": name, "version": "1.0.0", "interface": interface,
               "writes": ["txt"]})
    );
}

fn ok(steps: Value) {
    println!(
        "{}",
        json!({"schema": "dutchman.module-written/1", "ok": true, "history": "partly",
               "steps": steps, "notes": [{"severity": "Info", "message": "hello"}]})
    );
}

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap()
}

/// The ids of the steps in the handover's history, as a reply that gives each one `outcome`.
fn report_all(folder: &Path, outcome: &str) -> Value {
    let history: Value = std::fs::read(folder.join("history.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null);
    let steps = history["steps"].as_array().cloned().unwrap_or_default();
    Value::Array(
        steps
            .iter()
            .map(|step| json!({"id": step["id"], "outcome": outcome, "reason": "not written"}))
            .collect(),
    )
}

fn refuse(message: &str) -> ! {
    println!("{}", json!({"ok": false, "message": message}));
    std::process::exit(1);
}

/// What a sound module does with a folder that holds no history.
fn need_history(folder: &Path) {
    if !folder.join("history.json").exists() {
        refuse("this folder holds no history.json");
    }
}

fn write(mode: &str, folder: &Path, out: &Path) {
    match mode {
        // Writes into the folder it was given, which is its input.
        "scribble" => {
            need_history(folder);
            std::fs::write(folder.join("extra.txt"), "x").unwrap();
            std::fs::write(out, "hello").unwrap();
            ok(report_all(folder, "dropped"));
        }
        // Fails on a field it does not know.
        "strict-fields" => {
            need_history(folder);
            let text = std::fs::read_to_string(folder.join("history.json")).unwrap_or_default();
            if text.contains("x_future") {
                refuse("unexpected field x_future");
            }
            std::fs::write(out, "hello").unwrap();
            ok(report_all(folder, "dropped"));
        }
        // Says it mapped every step, also one of a kind it cannot know.
        "maps-all" => {
            need_history(folder);
            std::fs::write(out, "hello").unwrap();
            ok(report_all(folder, "mapped"));
        }
        // Refuses a folder with no history, but does not say why.
        "silent" => {
            if !folder.join("history.json").exists() {
                std::process::exit(1);
            }
            std::fs::write(out, "hello").unwrap();
            ok(report_all(folder, "dropped"));
        }
        // Gives every limit-respecting answer except that it reports some reasons too long.
        "long-text" => {
            need_history(folder);
            std::fs::write(out, "hello").unwrap();
            let mut steps = report_all(folder, "dropped");
            if let Some(first) = steps.get_mut(0) {
                first["reason"] = json!("r".repeat(600));
            }
            println!(
                "{}",
                json!({"schema": "dutchman.module-written/1", "ok": true, "history": "none",
                       "steps": steps,
                       "notes": [{"severity": "Odd", "message": "x"}, {"message": "y".repeat(1500), "severity": "Info"}]})
            );
        }
        "hang" => std::thread::sleep(Duration::from_secs(60)),
        // Ends at once, but leaves a program of its own behind that holds its output open.
        "leftover" => {
            std::fs::write(out, "hello").unwrap();
            ok(json!([]));
            let exe = std::env::current_exe().unwrap();
            #[allow(clippy::disallowed_methods, clippy::zombie_processes)]
            std::process::Command::new(&exe)
                .arg("linger")
                .current_dir(exe.parent().unwrap())
                .spawn()
                .unwrap();
        }
        "flood" => {
            let chunk = vec![b'x'; 65536];
            let mut stdout = std::io::stdout();
            for _ in 0..200 {
                if stdout
                    .write_all(&chunk)
                    .and_then(|()| stdout.flush())
                    .is_err()
                {
                    break;
                }
            }
        }
        // Writes without end, so only the running folder check can stop it.
        "fill-forever" => {
            let mut file = std::fs::File::create(out).unwrap();
            let chunk = vec![b'x'; 256 * 1024];
            for _ in 0..400 {
                if file.write_all(&chunk).and_then(|()| file.flush()).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        "bigfile" => {
            std::fs::write(out, vec![b'x'; 2 << 20]).unwrap();
            ok(json!([]));
        }
        "directory" => {
            std::fs::create_dir(out).unwrap();
            ok(json!([]));
        }
        "symlink" => {
            let target = cwd().join("real.txt");
            std::fs::write(&target, "hello").unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, out).unwrap();
            #[cfg(not(unix))]
            std::fs::create_dir(out).unwrap();
            ok(json!([]));
        }
        "second-file" => {
            std::fs::write(out, "hello").unwrap();
            std::fs::write(out.with_file_name("extra.txt"), "more").unwrap();
            ok(json!([]));
        }
        "no-file" => ok(json!([])),
        "empty-file" => {
            std::fs::File::create(out).unwrap();
            ok(json!([]));
        }
        "exit-fail" => {
            eprintln!("boom in {}", cwd().display());
            std::process::exit(3);
        }
        "refuse" => println!("{}", json!({"ok": false, "message": "cannot do that"})),
        "not-json" => println!("hello"),
        "wrong-schema" => println!(
            "{}",
            json!({"schema": "dutchman.module-written/2", "ok": true, "history": "kept"})
        ),
        // Shows what the module was given: a secret-looking variable must not be there.
        "env" => {
            let seen = |name: &str| {
                if std::env::var_os(name).is_some() {
                    "present"
                } else {
                    "absent"
                }
            };
            let text = format!(
                "token={} path={} cwd={}",
                seen("DUTCHMAN_TEST_SECRET_TOKEN"),
                seen("PATH"),
                cwd().display()
            );
            std::fs::write(out, text).unwrap();
            ok(json!([]));
        }
        // Reports ids the handover has (s1, s2), one twice, and one it never had.
        "reports" => {
            std::fs::write(out, "hello").unwrap();
            ok(json!([
                {"id": "s1", "outcome": "mapped"},
                {"id": "s2", "outcome": "frozen", "reason": "kept as a shape"},
                {"id": "s1", "outcome": "dropped"},
                {"id": "nope", "outcome": "mapped"},
            ]));
        }
        _ => {
            std::fs::write(out, "hello").unwrap();
            ok(json!([]));
        }
    }
}
