//! Runs the real binary to check `buddy level` on event logs written by hand.

use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

fn level(home: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .arg("level")
        .args(args)
        .env("BUDDY_HOME", home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", output.status);
    assert!(output.stderr.is_empty(), "wrote to stderr");
    String::from_utf8(output.stdout).unwrap()
}

/// The three counts.
fn counts(home: &TempDir) -> [u64; 3] {
    let answer: Value = serde_json::from_str(&level(home.path(), &["--json"])).unwrap();
    ["finished", "answered", "opened"].map(|name| answer[name].as_u64().unwrap())
}

/// One line of a log. `kind` is the name of a kind, or `opened:` and the ID of a bottle.
fn line(device: &str, session: &str, id: &str, kind: &str) -> String {
    let mut event = json!({
        "v": 1, "id": id, "device": device, "device_label": "laptop", "at": 1_800_000_000_000_u64,
        "host": "claude", "session": session, "project": "buddy", "kind": kind,
    });
    if let Some(bottle) = kind.strip_prefix("opened:") {
        event["kind"] = "opened".into();
        event["bottle"] = bottle.into();
    }
    format!("{event}\n")
}

/// A data directory with these files in `events/`.
fn home(logs: &[(&str, String)]) -> TempDir {
    let home = tempdir().unwrap();
    let events = home.path().join("events");
    fs::create_dir(&events).unwrap();
    for (name, log) in logs {
        fs::write(events.join(format!("{name}.jsonl")), log).unwrap();
    }
    home
}

/// The log of device `a` with one session. The IDs count from 0.
fn session(kinds: &[&str]) -> TempDir {
    let lines = kinds.iter().enumerate();
    let lines = lines.map(|(i, kind)| line("a", "s", &i.to_string(), kind));
    home(&[("a", lines.collect())])
}

#[test]
fn without_logs_it_is_level_one_and_nothing_is_written() {
    let home = tempdir().unwrap();
    let missing = home.path().join("missing");
    for home in [home.path(), &missing] {
        assert_eq!(
            level(home, &[]),
            "Level 1\n0 XP, 100 more for level 2\n\
             0 turns finished, 0 requests answered, 0 bottles opened\n"
        );
        let answer = level(home, &["--json"]);
        assert_eq!(
            answer,
            "{\"rules\":1,\"level\":1,\"xp\":0,\"level_xp\":0,\"next_level_xp\":100,\
             \"finished\":0,\"answered\":0,\"opened\":0}\n"
        );
    }
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn each_rule_counts_alone() {
    for (kinds, expected) in [
        (&["working", "working"][..], [0, 0, 0]),
        (&["working", "finished"], [1, 0, 0]),
        (&["working", "finished", "finished"], [1, 0, 0]),
        (&["needs_you", "working"], [0, 1, 0]),
        (&["needs_you", "ended"], [0, 0, 0]),
        (&["needs_you", "opened:0"], [0, 0, 1]),
        (&["needs_you", "opened:0", "opened:0"], [0, 0, 1]),
        (&["working", "opened:0", "opened:1", "opened:x"], [0, 0, 0]),
    ] {
        assert_eq!(counts(&session(kinds)), expected, "{kinds:?}");
    }
}

#[test]
fn it_tells_a_person_and_a_program_the_same() {
    let mut log = line("a", "s", "ask", "needs_you");
    for n in 0..155 {
        log += &line("a", "s", &format!("work-{n}"), "working");
        log += &line("a", "s", &format!("done-{n}"), "finished");
    }
    log += &line("a", "s", "open", "opened:ask");
    let home = home(&[("a", log)]);
    assert_eq!(
        level(home.path(), &[]),
        "Level 6\n1570 XP, 530 more for level 7\n\
         155 turns finished, 1 request answered, 1 bottle opened\n"
    );
    let answer: Value = serde_json::from_str(&level(home.path(), &["--json"])).unwrap();
    let expected = json!({
        "rules": 1, "level": 6, "xp": 1570, "level_xp": 1500, "next_level_xp": 2100,
        "finished": 155, "answered": 1, "opened": 1,
    });
    assert_eq!(answer, expected);
}

#[test]
fn one_and_many_are_worded_apart() {
    let one = session(&["finished"]);
    let text = level(one.path(), &[]);
    let counts = "1 turn finished, 0 requests answered, 0 bottles opened\n";
    assert!(text.ends_with(counts), "{text}");
    let two = session(&[
        "needs_you",
        "working",
        "needs_you",
        "finished",
        "opened:0",
        "opened:2",
    ]);
    let text = level(two.path(), &[]);
    let counts = "1 turn finished, 2 requests answered, 2 bottles opened\n";
    assert!(text.ends_with(counts), "{text}");
}

#[test]
fn two_devices_give_the_same_answer_in_either_order() {
    // Files are read by name, so swapping the names swaps the order.
    for (one, other) in [("a", "b"), ("b", "a")] {
        let first = line(one, "s", "1", "needs_you")
            + &line(one, "s", "2", "working")
            + &line(one, "s", "3", "finished")
            + &line(one, "s", "4", "opened:3");
        // The same session ID on another device is another session.
        let second = line(other, "s", "5", "opened:1")
            + &line(other, "s", "6", "opened:3")
            + &line(other, "s", "7", "finished");
        let home = home(&[(one, first), (other, second)]);
        assert_eq!(counts(&home), [2, 1, 2]);
    }
}

#[test]
fn a_second_copy_of_a_log_counts_once() {
    let log = line("b", "s", "1", "needs_you")
        + &line("b", "s", "2", "finished")
        + &line("b", "s", "3", "opened:1");
    for copy in ["a copy", "c copy"] {
        let home = home(&[("b", log.clone()), (copy, log.clone())]);
        assert_eq!(counts(&home), [1, 1, 1]);
    }
}

#[test]
fn malformed_lines_are_skipped() {
    let newer = line("a", "s", "9", "finished").replace("\"v\":1", "\"v\":2");
    let log = line("a", "s", "1", "needs_you")
        + "not json\n\n{\"v\":1}\n"
        + &newer
        + &line("a", "s", "2", "working")
        // Still on its way, without a line break.
        + line("a", "s", "3", "finished").trim_end();
    assert_eq!(counts(&home(&[("a", log)])), [0, 1, 0]);
}

#[test]
fn it_leaves_the_data_directory_alone_even_with_sync_set_up() {
    let log = line("a", "s", "1", "finished");
    let home = home(&[("a", log.clone())]);
    // Enough for hooks and views to start a sync.
    fs::write(home.path().join("sync.json"), "{}").unwrap();
    level(home.path(), &[]);
    level(home.path(), &["--json"]);
    let names = |dir: &Path| {
        let entries = fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let events = home.path().join("events");
    assert_eq!(names(home.path()), ["events", "sync.json"]);
    assert_eq!(names(&events), ["a.jsonl"]);
    assert_eq!(fs::read_to_string(events.join("a.jsonl")).unwrap(), log);
}

#[test]
fn a_closed_pipe_is_no_failure() {
    let home = tempdir().unwrap();
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let status = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .arg("level")
        .env("BUDDY_HOME", home.path())
        .stdin(Stdio::null())
        .stdout(writer)
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
}
