//! What is particular to Windows, with the real binary. Other tests skip what needs a Unix terminal,
//! signals or shell scripts.
#![cfg(windows)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::tempdir;

const BUDDY: &str = env!("CARGO_BIN_EXE_buddy");
/// Where Git for Windows has its shell. The `bash` on the `PATH` may be that of WSL.
const GIT_BASH: &str = r"C:\Program Files\Git\bin\bash.exe";

fn run(command: &mut Command, input: &str) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn stop() -> String {
    let cwd = r"C:\Users\someone\secret-client\web";
    json!({"hook_event_name": "Stop", "session_id": "demo", "cwd": cwd}).to_string()
}

/// The only event in this data directory.
fn event(home: &Path) -> Value {
    let logs: Vec<_> = fs::read_dir(home.join("events")).unwrap().collect();
    assert_eq!(logs.len(), 1);
    let log = fs::read_to_string(logs[0].as_ref().unwrap().path()).unwrap();
    assert!(!log.contains("secret-client"), "{log}");
    serde_json::from_str(&log).unwrap()
}

#[test]
fn data_goes_to_the_local_application_data() {
    let local = tempdir().unwrap();
    let mut hook = Command::new(BUDDY);
    hook.args(["hook", "claude"])
        .env_remove("BUDDY_HOME")
        .env("LOCALAPPDATA", local.path());
    let output = run(&mut hook, &stop());
    assert!(output.status.success() && output.stderr.is_empty());
    let event = event(&local.path().join("buddy"));
    assert_eq!(
        (&event["kind"], &event["project"]),
        (&json!("finished"), &json!("web"))
    );
}

#[test]
fn an_entry_for_claude_code_runs_in_git_bash() {
    let dir = tempdir().unwrap();
    let connect = |args: &[&str]| {
        let mut command = Command::new(BUDDY);
        command
            .args(args)
            .env("CLAUDE_CONFIG_DIR", dir.path().join("config"))
            .env("CODEX_HOME", dir.path().join("codex"));
        run(&mut command, "")
    };
    let output = connect(&["connect", "claude", "--yes"]);
    assert!(output.status.success(), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("Git Bash"));
    let again = connect(&["connect", "claude", "--yes"]);
    assert!(String::from_utf8_lossy(&again.stdout).contains("already connected"));

    let settings = fs::read(dir.path().join("config/settings.json")).unwrap();
    let settings: Value = serde_json::from_slice(&settings).unwrap();
    let hook = settings["hooks"]["Stop"][0]["hooks"][0]["command"].clone();
    let mut bash = Command::new(GIT_BASH);
    bash.args(["-c", hook.as_str().unwrap()])
        .env("BUDDY_HOME", dir.path().join("data"));
    let output = run(&mut bash, &stop());
    assert!(output.status.success(), "{output:?}");
    assert_eq!(event(&dir.path().join("data"))["kind"], "finished");

    // PowerShell would run its entries.
    let output = connect(&["connect", "codex", "--yes"]);
    assert!(!output.status.success() && !dir.path().join("codex").exists());
}

#[test]
fn a_stream_ends_once_nobody_reads_it() {
    let home = tempdir().unwrap();
    let mut child = Command::new(BUDDY)
        .arg("frames")
        .env("BUDDY_HOME", home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let first: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(first["type"], "frame");
    drop(lines);
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if start.elapsed() > Duration::from_secs(10) {
            child.kill().unwrap();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert!(status.is_some_and(|status| status.success()), "{status:?}");
}
