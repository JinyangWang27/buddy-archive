//! Runs the real binary the way Claude Code and Codex run hooks.

#[cfg(unix)]
mod executable;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

#[cfg(unix)]
use executable::write_script;

const SECRET: &str = "do not store this";
/// The variables that decide about the pane.
const TERMINALS: [&str; 7] = [
    "TERM_PROGRAM",
    "REX_BLOCK",
    "REX_SERVER",
    "TMUX_PANE",
    "TMUX",
    "CMUX_SURFACE_ID",
    "CMUX_SOCKET_PATH",
];

/// Runs one hook and checks what must hold for every input. Returns its stderr.
fn hook(home: &Path, args: &[&str], input: &[u8]) -> String {
    hook_in(&[], home, args, input)
}

/// The same with the variables a terminal sets. Those of the real one are never passed on.
fn hook_in(terminal: &[(&str, &str)], home: &Path, args: &[&str], input: &[u8]) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
    for name in TERMINALS {
        command.env_remove(name);
    }
    let mut child = command
        .envs(terminal.iter().copied())
        .arg("hook")
        .args(args)
        .env("BUDDY_HOME", home)
        // No program below the real home directory is ever found.
        .env("HOME", home)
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

const CODEX_SESSION: &str = "00000000-0000-7000-8000-0000000000c1";

/// Shaped like the input schemas of Codex 0.179.0, with a value to look for in each private field.
fn codex_payload(event: &str) -> Value {
    let mut payload = json!({
        "session_id": CODEX_SESSION,
        "transcript_path": format!("/Users/someone/.codex/sessions/{SECRET}.jsonl"),
        "cwd": "/Users/someone/secret-client/buddy",
        "hook_event_name": event,
    });
    let turn = json!({"turn_id": SECRET, "model": SECRET, "permission_mode": "default"});
    let tool = json!({
        "tool_name": "Bash",
        "tool_use_id": SECRET,
        "tool_input": {"command": SECRET, "description": SECRET},
    });
    let parts = match event {
        "SessionEnd" => vec![json!({"reason": "other"})],
        "UserPromptSubmit" => vec![turn, json!({"prompt": SECRET})],
        "PreToolUse" => vec![turn, tool],
        // A permission request has no `tool_use_id`, but one more field to leave out does no harm.
        "PermissionRequest" => vec![turn, tool],
        "PostToolUse" => vec![turn, tool, json!({"tool_response": {"output": SECRET}})],
        "Stop" => vec![
            turn,
            json!({"stop_hook_active": false, "last_assistant_message": SECRET}),
        ],
        _ => vec![turn],
    };
    for part in parts {
        let part = part.as_object().unwrap().clone();
        payload.as_object_mut().unwrap().extend(part);
    }
    payload
}

fn send_codex(home: &TempDir, event: &str, extra: Value) {
    let mut payload = codex_payload(event);
    let fields = extra.as_object().unwrap().clone();
    payload.as_object_mut().unwrap().extend(fields);
    let errors = hook(home.path(), &["codex"], payload.to_string().as_bytes());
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
    assert_line_of(home, "claude", "s1", kind);
}

fn assert_line_of(home: &TempDir, host: &str, session: &str, kind: &str) {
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
    assert_eq!(line["host"], host);
    assert_eq!(line["session"], session);
    assert_eq!(line["project"], "buddy");
    assert_eq!(line["kind"], kind);
    assert!(line["at"].as_u64().unwrap() > 0);
    assert!(!line["id"].as_str().unwrap().is_empty());
    assert_eq!(line["device_label"], format!("device-{}", &device[..4]));
    // A new field would leave the device with every sync, so adding one must be deliberate.
    assert_eq!(line.as_object().unwrap().len(), 9);
}

/// Runs `buddy device-name`. Returns its stdout if it succeeded, else its stderr.
fn device_name(home: &TempDir, args: &[&str]) -> Result<String, String> {
    let output = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .arg("device-name")
        .args(args)
        .env("BUDDY_HOME", home.path())
        .env("HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    if !output.status.success() {
        assert!(
            output.stdout.is_empty(),
            "{args:?} failed and wrote to stdout"
        );
        return Err(errors);
    }
    assert_eq!(errors, "", "{args:?}");
    Ok(String::from_utf8(output.stdout).unwrap())
}

fn labels(home: &TempDir) -> Vec<String> {
    let event = |line| serde_json::from_str::<Value>(line).unwrap();
    let label = |event: Value| event["device_label"].as_str().unwrap().to_string();
    log(home).lines().map(event).map(label).collect()
}

/// The name of a device whose user chose none.
fn default_name(home: &TempDir) -> String {
    let device = fs::read_to_string(home.path().join("device-id")).unwrap();
    format!("device-{}", &device[..4])
}

#[test]
fn a_device_without_a_name_is_called_after_its_id() {
    let home = tempdir().unwrap();
    // This also works before the first event.
    let printed = device_name(&home, &[]).unwrap();
    send(&home, "s1", "Stop", json!({}));
    send_codex(&home, "Stop", json!({}));
    let name = default_name(&home);
    assert_eq!(printed, format!("{name}\n"));
    assert_eq!(labels(&home), [name.as_str(); 2]);
    assert!(!home.path().join("device-name").exists());
    #[cfg(unix)]
    {
        let system = rustix::system::uname();
        let host = system.nodename().to_string_lossy();
        assert_ne!(name, host);
        assert_ne!(name, host.split('.').next().unwrap());
    }
}

#[test]
fn events_carry_the_name_the_user_chose_from_then_on() {
    let home = tempdir().unwrap();
    send(&home, "s1", "Stop", json!({}));
    let before = log(&home);
    let longest = "ä".repeat(32);
    for name in ["  Büro am Fenster \n", &longest] {
        let line = format!("{}\n", name.trim());
        assert_eq!(device_name(&home, &[name]).unwrap(), line);
        assert_eq!(device_name(&home, &[]).unwrap(), line);
        send(&home, "s1", "Stop", json!({}));
        send_codex(&home, "Stop", json!({}));
    }
    let default = default_name(&home);
    let office = "Büro am Fenster";
    let expected = [default.as_str(), office, office, &longest, &longest];
    assert_eq!(labels(&home), expected);
    // What was written before stays as it is.
    assert!(log(&home).starts_with(&before));
    // The ID, the name, the logs, and the pane record of Codex with its lock, without leftovers. The
    // name is not among the logs.
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 5);
    assert_eq!(fs::read_dir(home.path().join("events")).unwrap().count(), 1);
}

#[test]
fn an_invalid_name_is_refused_and_changes_nothing() {
    let home = tempdir().unwrap();
    let long = "n".repeat(33);
    let invalid = ["", " \n", &long, "a\tb", "a\x1b[2Jb", "a\nb"];
    for name in invalid {
        assert!(device_name(&home, &[name]).is_err(), "{name:?}");
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
    device_name(&home, &["desk"]).unwrap();
    for name in invalid {
        let errors = device_name(&home, &[name]).unwrap_err();
        assert!(errors.contains("character"), "{name:?}: {errors}");
        assert_eq!(device_name(&home, &[]).unwrap(), "desk\n");
    }
}

#[test]
fn a_broken_name_file_costs_neither_the_event_nor_a_word() {
    let long = "n".repeat(33);
    // Not read to its end, so the name at its start does not count either.
    let padded = format!("desk{}", " ".repeat(300));
    let contents = [
        &b""[..],
        b" \n",
        b"a\x1bb",
        b"\xff\xfe",
        long.as_bytes(),
        padded.as_bytes(),
    ];
    for content in contents {
        let home = tempdir().unwrap();
        fs::write(home.path().join("device-name"), content).unwrap();
        send(&home, "s1", "Stop", json!({}));
        assert_eq!(labels(&home), [default_name(&home)], "{content:?}");
    }
    let home = tempdir().unwrap();
    fs::create_dir(home.path().join("device-name")).unwrap();
    send(&home, "s1", "Stop", json!({}));
    assert_eq!(labels(&home), [default_name(&home)]);
    // Setting a name cannot replace a directory. It says so and leaves no draft behind.
    let errors = device_name(&home, &["desk"]).unwrap_err();
    assert!(errors.starts_with("buddy device-name: "), "{errors}");
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 3);
}

#[test]
fn each_mapped_codex_event_appends_one_line_without_private_data() {
    for (event, extra, kind) in [
        ("UserPromptSubmit", json!({}), "working"),
        ("PostToolUse", json!({}), "working"),
        // Subagents report under the session of their parent.
        (
            "PostToolUse",
            json!({"agent_id": SECRET, "agent_type": SECRET}),
            "working",
        ),
        ("PermissionRequest", json!({}), "needs_you"),
        (
            "PreToolUse",
            json!({"tool_name": "request_user_input", "tool_input": {"questions": [SECRET]}}),
            "needs_you",
        ),
        ("Stop", json!({}), "finished"),
        ("Interrupt", json!({}), "ended"),
        ("SessionEnd", json!({"transcript_path": null}), "ended"),
    ] {
        let home = tempdir().unwrap();
        send_codex(&home, event, extra);
        assert_line_of(&home, "codex", CODEX_SESSION, kind);
        assert!(!log(&home).contains("request_user_input"));
    }
}

#[test]
fn unmapped_codex_events_record_nothing() {
    let home = tempdir().unwrap();
    for event in [
        "SessionStart",
        "PreToolUse",
        "SubagentStart",
        "SubagentStop",
        "PreCompact",
        "PostCompact",
        "PreModelRequest",
        "PostModelRequest",
        "SomethingNew",
    ] {
        send_codex(&home, event, json!({}));
    }
    // This one asks without waiting for an answer.
    let ask = json!({"tool_name": "request_user_input_async"});
    send_codex(&home, "PreToolUse", ask);
    assert!(!home.path().join("events").exists());
}

#[test]
fn hosts_do_not_share_events_or_sessions() {
    let home = tempdir().unwrap();
    // Names that only the other host uses.
    let ask = json!({"notification_type": "permission_prompt"});
    send_codex(&home, "Notification", ask);
    send(&home, "s1", "PermissionRequest", json!({}));
    send(&home, "s1", "Interrupt", json!({}));
    let ask = json!({"tool_name": "request_user_input"});
    send(&home, "s1", "PreToolUse", ask);
    assert!(!home.path().join("events").exists());
    // The same ID with another host is another session, so its first tool call is news.
    send(&home, CODEX_SESSION, "PostToolUse", json!({}));
    send_codex(&home, "PostToolUse", json!({}));
    send_codex(&home, "PostToolUse", json!({}));
    assert_eq!(kinds(&home), ["working"; 2]);
    send_codex(&home, "PermissionRequest", json!({}));
    send(&home, CODEX_SESSION, "PostToolUse", json!({}));
    send_codex(&home, "PostToolUse", json!({}));
    let expected = ["working", "working", "needs_you", "working"];
    assert_eq!(kinds(&home), expected);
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
        for host in ["claude", "codex"] {
            assert_ne!(hook(home.path(), &[host], input), "");
        }
    }
    let stop = codex_payload("Stop").to_string();
    for args in [&[][..], &["other"], &["Codex"], &["--nonsense"]] {
        let errors = hook(home.path(), args, stop.as_bytes());
        assert!(errors.contains("unknown host"), "{errors}");
    }
    for args in [["claude", "--extra"], ["codex", "--extra"]] {
        hook(home.path(), &args, b"{}");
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
#[cfg(unix)]
const TMUX: [(&str, &str); 2] = [("TMUX_PANE", "%12"), ("TMUX", "/tmp/tmux/default,77,0")];
const SURFACE: &str = "00000000-0000-4000-8000-0000000000AB";
const CMUX: [(&str, &str); 2] = [
    ("CMUX_SURFACE_ID", SURFACE),
    ("CMUX_SOCKET_PATH", "/tmp/cmux/cmux.sock"),
];
#[cfg(unix)]
const IN_TMUX: [(&str, &str); 1] = [("TERM_PROGRAM", "tmux")];
#[cfg(unix)]
const IN_CMUX: [(&str, &str); 1] = [("TERM_PROGRAM", "ghostty")];

fn stop_in(terminal: &[(&str, &str)], home: &Path) -> String {
    let input = json!({"session_id": "s1", "cwd": "/tmp/buddy", "hook_event_name": "Stop"});
    hook_in(terminal, home, &["claude"], input.to_string().as_bytes())
}

// The sockets of tmux and cmux exist only there.
#[cfg(unix)]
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
    let cmux = json!([{
        "host": "claude", "session": "s1",
        "terminal": "cmux", "surface": SURFACE, "socket": "/tmp/cmux/cmux.sock",
    }]);
    // Set in cmux too, and nobody's business.
    let others = [
        ("CMUX_WORKSPACE_ID", "00000000-0000-4000-8000-0000000000AC"),
        ("CMUX_SOCKET_PASSWORD", SECRET),
        ("CMUX_SOCKET_CAPABILITY", SECRET),
    ];
    for (terminal, expected) in [
        (REX.to_vec(), rex),
        (TMUX.to_vec(), tmux.clone()),
        ([&CMUX[..], &others].concat(), cmux.clone()),
        // tmux inside cmux.
        ([CMUX, TMUX].concat(), tmux.clone()),
        ([&IN_TMUX[..], &CMUX, &TMUX].concat(), tmux),
        // cmux, started from a Rex pane.
        ([&IN_CMUX[..], &REX, &CMUX].concat(), cmux),
    ] {
        let home = tempdir().unwrap();
        assert_eq!(stop_in(&terminal, home.path()), "");
        let panes = fs::read_to_string(home.path().join("panes.json")).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&panes).unwrap(), expected);
        assert_eq!(fs::read_dir(home.path().join("events")).unwrap().count(), 1);
        assert_line(&home, "finished");
        let log = log(&home);
        for local in [
            "block", "rex", "%12", "tmux", "pane", "cmux", SURFACE, SECRET,
        ] {
            assert!(!log.contains(local), "{local} in {log}");
        }
    }
}

#[test]
fn an_unknown_terminal_or_a_malformed_pane_records_nothing() {
    for terminal in [
        &[][..],
        &[("TERM_PROGRAM", "other")],
        // An editor started from a Rex pane.
        &[REX[0], REX[1], ("TERM_PROGRAM", "vscode")],
        &[("REX_BLOCK", "--help")],
        &[("CMUX_SURFACE_ID", "surface:4")],
        &[CMUX[0], ("CMUX_SOCKET_PATH", "--help")],
        // cmux names the socket, but no surface.
        &CMUX[1..],
    ] {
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

/// Runs a Codex hook as the leader of its own process group, like Codex does, with a `ps` that
/// reports `terminal` for the process that started it.
#[cfg(unix)]
fn codex_stop_below(terminal: &str, vars: &[(&str, &str)], home: &TempDir) {
    use std::os::unix::process::CommandExt;

    let bin = tempdir().unwrap();
    let ps = bin.path().join("ps");
    // The hook started `ps`, so it is the parent. Its own parent is made up.
    let script =
        format!("#!/bin/sh\necho \"1 0 ??\"\necho \"$PPID 4242 ??\"\necho \"4242 1 {terminal}\"\n");
    write_script(&ps, &script);
    // macOS takes up to half a second for the first start of a new script, which is all the time the
    // hook gives `ps`. The second start takes a hundredth of a second.
    Command::new(&ps).output().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
    for name in TERMINALS {
        command.env_remove(name);
    }
    let mut child = command
        .args(["hook", "codex"])
        .envs(vars.iter().copied())
        .env("BUDDY_HOME", home.path())
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = codex_payload("Stop").to_string();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn a_codex_pane_counts_only_if_codex_itself_has_a_terminal() {
    let panes = |home: &TempDir| -> Value {
        let panes = fs::read_to_string(home.path().join("panes.json")).unwrap();
        serde_json::from_str(&panes).unwrap()
    };
    let rex = json!([{
        "host": "codex", "session": CODEX_SESSION,
        "terminal": "rex", "block": BLOCK, "server": "unix:///tmp/rex/server.sock",
    }]);
    let cmux = json!([{
        "host": "codex", "session": CODEX_SESSION,
        "terminal": "cmux", "surface": SURFACE, "socket": "/tmp/cmux/cmux.sock",
    }]);
    for (vars, expected) in [
        (REX.to_vec(), rex),
        (CMUX.to_vec(), cmux.clone()),
        ([&IN_CMUX[..], &REX, &CMUX].concat(), cmux),
        (
            [&REX[..], &[("TERM_PROGRAM", "vscode")]].concat(),
            json!([]),
        ),
    ] {
        let home = tempdir().unwrap();
        codex_stop_below("ttys001", &vars, &home);
        assert_line_of(&home, "codex", CODEX_SESSION, "finished");
        assert_eq!(panes(&home), expected, "{vars:?}");
        // Resumed through the shared server, whose variables belong to some other terminal.
        codex_stop_below("??", &vars, &home);
        assert_eq!(panes(&home), json!([]));
        assert_eq!(kinds(&home), ["finished"; 2]);
    }
}
