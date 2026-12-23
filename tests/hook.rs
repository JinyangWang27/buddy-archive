//! Runs the real binary the way Claude Code runs hooks.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const SECRET: &str = "do not store this";

/// Runs one hook and checks what must hold for every input. Returns its stderr.
fn hook(home: &Path, args: &[&str], input: &[u8]) -> String {
    hook_in(&[], home, args, input)
}

/// The same with the variables a terminal sets. Those of the real one are never passed on.
fn hook_in(terminal: &[(&str, &str)], home: &Path, args: &[&str], input: &[u8]) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
    for name in ["REX_BLOCK", "REX_SERVER", "TMUX_PANE", "TMUX"] {
        command.env_remove(name);
    }
    let mut child = command
        .envs(terminal.iter().copied())
        .arg("hook")
        .args(args)
        .env("BUDDY_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{args:?}: {}", output.status);
    assert!(output.stdout.is_empty(), "{args:?} wrote to stdout");
    String::from_utf8(output.stderr).unwrap()
}

fn send(home: &TempDir, session: &str, event: &str, extra: Value) {
    let mut payload = json!({
        "session_id": session,
        "transcript_path": format!("/private/{SECRET}.jsonl"),
        "cwd": "/Users/someone/secret-client/buddy",
        "hook_event_name": event,
    });
    let fields = extra.as_object().unwrap().clone();
    payload.as_object_mut().unwrap().extend(fields);
    let errors = hook(home.path(), &["claude"], payload.to_string().as_bytes());
    assert_eq!(errors, "", "{event}");
}

fn log(home: &TempDir) -> String {
    let Ok(device) = fs::read_to_string(home.path().join("device-id")) else {
        return String::new();
    };
    let path = home.path().join(format!("events/{device}.jsonl"));
    fs::read_to_string(path).unwrap_or_default()
}

fn kinds(home: &TempDir) -> Vec<String> {
    let kind = |line| serde_json::from_str::<Value>(line).unwrap()["kind"].clone();
    let text = |kind: Value| kind.as_str().unwrap().to_string();
    log(home).lines().map(kind).map(text).collect()
}

#[test]
fn each_mapped_event_appends_one_line_without_private_data() {
    for (event, extra, kind) in [
        ("UserPromptSubmit", json!({"prompt": SECRET}), "working"),
        (
            "PostToolUse",
            json!({"tool_name": "SecretTool", "tool_input": {"command": SECRET}}),
            "working",
        ),
        ("PostToolUseFailure", json!({"error": SECRET}), "working"),
        (
            "Stop",
            json!({"last_assistant_message": SECRET}),
            "finished",
        ),
        ("SessionEnd", json!({"reason": "other"}), "ended"),
    ] {
        let home = tempdir().unwrap();
        send(&home, "s1", event, extra);
        assert_line(&home, kind);
    }
    for notification in [
        "permission_prompt",
        "elicitation_dialog",
        "elicitation_url_dialog",
    ] {
        let home = tempdir().unwrap();
        let extra = json!({"message": SECRET, "notification_type": notification});
        send(&home, "s1", "Notification", extra);
        assert_line(&home, "needs_you");
    }
}

fn assert_line(home: &TempDir, kind: &str) {
    let text = log(home);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.ends_with('\n'));
    for private in [SECRET, "SecretTool", "secret-client", "someone", "/"] {
        assert!(!text.contains(private), "{private} in {text}");
    }
    let line: Value = serde_json::from_str(&text).unwrap();
    let device = fs::read_to_string(home.path().join("device-id")).unwrap();
    assert_eq!(line["v"], 1);
    assert_eq!(line["device"], device);
    assert_eq!(line["host"], "claude");
    assert_eq!(line["session"], "s1");
    assert_eq!(line["project"], "buddy");
    assert_eq!(line["kind"], kind);
    assert!(line["at"].as_u64().unwrap() > 0);
    assert!(!line["id"].as_str().unwrap().is_empty());
    assert!(!line["device_label"].as_str().unwrap().contains('.'));
    // A new field would leave the device with every sync, so adding one must be deliberate.
    assert_eq!(line.as_object().unwrap().len(), 9);
}

#[test]
fn tool_calls_are_recorded_only_when_the_state_changes() {
    let home = tempdir().unwrap();
    let tool = |session| send(&home, session, "PostToolUse", json!({}));
    send(&home, "s1", "UserPromptSubmit", json!({}));
    tool("s1");
    tool("s1");
    assert_eq!(kinds(&home), ["working"]);
    tool("s2");
    assert_eq!(kinds(&home), ["working"; 2]);
    let ask = json!({"notification_type": "permission_prompt"});
    send(&home, "s1", "Notification", ask);
    tool("s1");
    tool("s1");
    tool("s2");
    let expected = ["working", "working", "needs_you", "working"];
    assert_eq!(kinds(&home), expected);
}

#[test]
fn a_long_running_session_leaves_a_heartbeat() {
    let home = tempdir().unwrap();
    send(&home, "s1", "UserPromptSubmit", json!({}));
    let device = fs::read_to_string(home.path().join("device-id")).unwrap();
    let mut line: Value = serde_json::from_str(&log(&home)).unwrap();
    line["at"] = json!(line["at"].as_u64().unwrap() - 61_000);
    let path = home.path().join(format!("events/{device}.jsonl"));
    fs::write(path, format!("{line}\n")).unwrap();
    send(&home, "s1", "PostToolUse", json!({}));
    assert_eq!(kinds(&home), ["working"; 2]);
}

#[test]
fn an_unfinished_line_does_not_count_as_the_last_state() {
    let home = tempdir().unwrap();
    let ask = json!({"notification_type": "permission_prompt"});
    send(&home, "s1", "Notification", ask);
    let device = fs::read_to_string(home.path().join("device-id")).unwrap();
    let mut line: Value = serde_json::from_str(&log(&home)).unwrap();
    line["id"] = json!("unfinished");
    line["kind"] = json!("working");
    let path = home.path().join(format!("events/{device}.jsonl"));
    // Everything but the line break arrived, so readers still see a session that waits.
    fs::write(path, format!("{}{line}", log(&home))).unwrap();
    send(&home, "s1", "PostToolUse", json!({}));
    assert_eq!(kinds(&home), ["needs_you", "working", "working"]);
    // The new event closed the unfinished line, so the next tool call is no news.
    send(&home, "s1", "PostToolUse", json!({}));
    assert_eq!(kinds(&home).len(), 3);
}

#[test]
fn unmapped_events_record_nothing() {
    let home = tempdir().unwrap();
    send(&home, "s1", "PreToolUse", json!({}));
    send(&home, "s1", "Notification", json!({}));
    // An idle prompt follows every finished turn, which already left its bottle.
    for other in ["auth_success", "idle_prompt"] {
        let other = json!({"notification_type": other});
        send(&home, "s1", "Notification", other);
    }
    assert!(!home.path().join("events").exists());
}

#[test]
fn bad_input_never_disturbs_the_host() {
    let home = tempdir().unwrap();
    for input in [&b""[..], b"garbage", b"[]", b"{}", b"\xff\xfe", b"{\"hook"] {
        assert_ne!(hook(home.path(), &["claude"], input), "");
    }
    for args in [&[][..], &["codex"], &["--nonsense"], &["claude", "--extra"]] {
        hook(home.path(), args, b"{}");
    }
    assert!(!home.path().join("events").exists());
}

#[test]
fn an_unwritable_data_directory_never_disturbs_the_host() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "").unwrap();
    let input = json!({"session_id": "s1", "hook_event_name": "Stop"}).to_string();
    let errors = hook(&file.join("home"), &["claude"], input.as_bytes());
    assert!(errors.starts_with("buddy hook: "), "{errors}");
}

const BLOCK: &str = "block:00000000-0000-7000-8000-000000000001";
const REX: [(&str, &str); 2] = [
    ("REX_BLOCK", BLOCK),
    ("REX_SERVER", "unix:///tmp/rex/server.sock"),
];
const TMUX: [(&str, &str); 2] = [("TMUX_PANE", "%12"), ("TMUX", "/tmp/tmux/default,77,0")];

fn stop_in(terminal: &[(&str, &str)], home: &Path) -> String {
    let input = json!({"session_id": "s1", "cwd": "/tmp/buddy", "hook_event_name": "Stop"});
    hook_in(terminal, home, &["claude"], input.to_string().as_bytes())
}

#[test]
fn the_pane_is_recorded_outside_the_synced_log() {
    let rex = json!([{
        "host": "claude", "session": "s1",
        "terminal": "rex", "block": BLOCK, "server": "unix:///tmp/rex/server.sock",
    }]);
    let tmux = json!([{
        "host": "claude", "session": "s1",
        "terminal": "tmux", "pane": "%12", "socket": "/tmp/tmux/default",
    }]);
    for (terminal, expected) in [(REX, rex), (TMUX, tmux)] {
        let home = tempdir().unwrap();
        assert_eq!(stop_in(&terminal, home.path()), "");
        let panes = fs::read_to_string(home.path().join("panes.json")).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&panes).unwrap(), expected);
        assert_eq!(fs::read_dir(home.path().join("events")).unwrap().count(), 1);
        assert_line(&home, "finished");
        let log = log(&home);
        for local in ["block", "rex", "%12", "tmux", "pane"] {
            assert!(!log.contains(local), "{local} in {log}");
        }
    }
}

#[test]
fn an_unknown_terminal_or_a_malformed_pane_records_nothing() {
    let malformed = [("REX_BLOCK", "--help")];
    for terminal in [&[][..], &[("TERM_PROGRAM", "other")], &malformed] {
        let home = tempdir().unwrap();
        assert_eq!(stop_in(terminal, home.path()), "");
        assert_eq!(kinds(&home), ["finished"]);
        assert!(!home.path().join("panes.json").exists());
    }
}

#[test]
fn a_pane_that_cannot_be_recorded_does_not_cost_the_event() {
    let home = tempdir().unwrap();
    fs::create_dir(home.path().join("panes.json")).unwrap();
    let errors = stop_in(&REX, home.path());
    assert!(errors.starts_with("buddy hook: "), "{errors}");
    assert_eq!(kinds(&home), ["finished"]);
}
