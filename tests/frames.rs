//! Runs the real binary to check the stream of `buddy frames`.
#![cfg(unix)]

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use tempfile::tempdir;

const LIMIT: Duration = Duration::from_secs(5);
/// What the stream may take to end. It looks eight times a second.
const PROMPT: Duration = Duration::from_secs(1);
const SPECIES: [&str; 5] = ["glint", "sprout", "ripple", "ember", "pebble"];
/// The body and what sits on it stay left of this column. Only the raised arm crosses it.
const ARM: usize = 16;

/// A pipe only closes once no process holds a copy of its end, so none may inherit it, not even one
/// that another test starts between its creation and the flag that keeps it private.
fn alone() -> MutexGuard<'static, ()> {
    static SPAWNING: Mutex<()> = Mutex::new(());
    SPAWNING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn frames(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
    command
        .arg("frames")
        .args(args)
        .env("BUDDY_HOME", home)
        .stdin(Stdio::null());
    command
}

/// A running stream whose messages are read along.
struct Stream {
    child: Child,
    messages: Receiver<Value>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Stream {
    fn start(home: &Path, args: &[&str]) -> Self {
        let mut child = {
            let _alone = alone();
            let mut command = frames(home, args);
            command.stdout(Stdio::piped()).spawn().unwrap()
        };
        let messages = read_in_background(child.stdout.take().unwrap());
        Self { child, messages }
    }

    fn next(&self) -> Value {
        self.messages.recv_timeout(LIMIT).expect("no message")
    }

    /// The next message for which `wanted` holds.
    fn wait_for(&self, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + LIMIT;
        while Instant::now() < deadline {
            let message = self.next();
            if wanted(&message) {
                return message;
            }
        }
        panic!("never saw {what}");
    }

    fn state(&self) -> Value {
        self.wait_for("a state", |m| m["type"] == "state")
    }
}

fn read_in_background(stdout: ChildStdout) -> Receiver<Value> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let message = serde_json::from_str(&line).expect("a line is not JSON");
            if sender.send(message).is_err() {
                return;
            }
        }
    });
    receiver
}

/// The pixels of a frame as rows of red, green, blue and alpha.
fn decode(frame: &Value) -> Vec<Vec<[u8; 4]>> {
    assert_eq!((&frame["v"], &frame["type"]), (&json!(1), &json!("frame")));
    let size = |key: &str| frame[key].as_u64().unwrap() as usize;
    let bytes = STANDARD.decode(frame["pixels"].as_str().unwrap()).unwrap();
    assert_eq!(bytes.len(), size("width") * size("height") * 4);
    let pixels = bytes.as_chunks::<4>().0;
    pixels.chunks(size("width")).map(<[_]>::to_vec).collect()
}

fn is_waving(message: &Value) -> bool {
    message["type"] == "frame"
        && decode(message)
            .iter()
            .any(|row| row[ARM..].iter().any(|pixel| pixel[3] > 0))
}

fn is_calm(message: &Value) -> bool {
    message["type"] == "frame" && !is_waving(message)
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_millis() as u64
}

/// Adds an event to the log of a device.
fn record(home: &Path, device: &str, session: &str, kind: &str, at: u64) {
    let events = home.join("events");
    fs::create_dir_all(&events).unwrap();
    let event = json!({
        "v": 1, "id": format!("{device}-{session}-{kind}"), "device": device,
        "device_label": format!("{device}-label"), "at": at, "host": "claude",
        "session": session, "project": "web", "kind": kind,
    });
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(events.join(format!("{device}.jsonl")))
        .unwrap();
    log.write_all(format!("{event}\n").as_bytes()).unwrap();
}

/// Waits for the end of a child and checks that it was a prompt and successful one.
fn ends(child: &mut Child, what: &str) {
    let asked = Instant::now();
    let status: ExitStatus = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if asked.elapsed() > PROMPT {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{what}: still running");
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert!(status.success(), "{what}: {status}");
}

#[test]
fn every_species_starts_with_a_frame_on_an_empty_background() {
    let home = tempdir().unwrap();
    let mut seen = HashSet::new();
    for species in SPECIES {
        let stream = Stream::start(home.path(), &["--species", species]);
        let first = stream.next();
        let picture = decode(&first);
        assert_eq!((picture.len(), picture[0].len()), (16, 20), "{species}");
        let pixels: Vec<[u8; 4]> = picture.concat();
        let empty = pixels.iter().filter(|p| **p == [0; 4]).count();
        let solid = pixels.iter().filter(|p| p[3] == 255).count();
        assert_eq!(empty + solid, pixels.len(), "{species}");
        assert!(empty > 100 && solid > 100, "{species}: {empty} {solid}");
        assert_eq!(picture[0][0], [0; 4], "{species}");
        assert!(is_calm(&first), "{species}");
        assert!(seen.insert(pixels), "{species} looks like another");
        let next = stream.wait_for("another frame", |m| m["type"] == "frame");
        assert_ne!(first["pixels"], next["pixels"], "{species} repeats");
    }
    let default = Stream::start(home.path(), &[]).next();
    assert!(!seen.insert(decode(&default).concat()));
    // Reading writes nothing.
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
}

#[test]
fn the_stream_follows_the_logs_of_every_device() {
    let home = tempdir().unwrap();
    let home = home.path();
    let stream = Stream::start(home, &[]);
    let nothing = json!({"v": 1, "type": "state", "waiting": 0, "working": 0, "bottles": []});
    assert_eq!(stream.state(), nothing);

    record(home, "own", "s1", "working", now());
    let state = stream.state();
    assert_eq!(
        (&state["waiting"], &state["working"]),
        (&json!(0), &json!(1))
    );

    let done = now() - 125_000;
    record(home, "own", "s1", "finished", done);
    assert_eq!(stream.state()["bottles"][0]["urgent"], false);

    // The log of another device appears.
    let asked = now() - 65_000;
    record(home, "other", "s2", "needs_you", asked);
    let bottle = |urgent, at: u64, device: &str, news: &str| {
        let lines = [
            format!("claude · web · {device} — {news}"),
            format!("web · {device} — {news}"),
            format!("web — {news}"),
            format!("web — {}", news.split(" · ").next().unwrap()),
        ];
        json!({"urgent": urgent, "at": at, "lines": lines})
    };
    let expected = json!({
        "v": 1, "type": "state", "waiting": 1, "working": 0,
        "bottles": [
            bottle(true, asked, "other-label", "waiting for you · 1m ago"),
            bottle(false, done, "own-label", "finished · 2m ago"),
        ],
    });
    assert_eq!(stream.state(), expected);
    stream.wait_for("the waving pose", is_waving);

    record(home, "other", "s2", "working", now());
    let state = stream.state();
    assert_eq!(
        (&state["waiting"], &state["working"]),
        (&json!(0), &json!(1))
    );
    assert_eq!(state["bottles"].as_array().unwrap().len(), 1);
    stream.wait_for("the calm pose", is_calm);
}

#[test]
fn a_stream_that_starts_while_a_session_waits_waves_at_once() {
    let home = tempdir().unwrap();
    record(home.path(), "own", "s", "needs_you", now());
    assert!(is_waving(&Stream::start(home.path(), &[]).next()));
}

#[test]
fn a_state_carries_the_two_hundred_most_urgent_bottles() {
    let home = tempdir().unwrap();
    let at = now();
    for session in 0..210 {
        record(home.path(), "own", &format!("f{session}"), "finished", at);
    }
    for session in 0..3 {
        record(home.path(), "own", &format!("n{session}"), "needs_you", at);
    }
    let state = Stream::start(home.path(), &[]).state();
    let bottles = state["bottles"].as_array().unwrap();
    assert_eq!(bottles.len(), 200);
    assert_eq!(
        bottles
            .iter()
            .filter(|bottle| bottle["urgent"] == true)
            .count(),
        3
    );
    assert_eq!(state["waiting"], 3);
}

#[test]
fn only_changes_are_sent() {
    let home = tempdir().unwrap();
    record(home.path(), "own", "s", "needs_you", now());
    let stream = Stream::start(home.path(), &[]);
    thread::sleep(Duration::from_secs(2));
    let (frames, states): (Vec<_>, Vec<_>) = stream
        .messages
        .try_iter()
        .partition(|m| m["type"] == "frame");
    assert_eq!(states.len(), 1);
    assert!((2..=17).contains(&frames.len()), "{}", frames.len());
    assert!(frames.windows(2).all(|f| f[0] != f[1]));
}

#[test]
fn a_closed_stdout_ends_the_stream() {
    let home = tempdir().unwrap();
    for what in ["pipe", "socket"] {
        for read_first in [true, false] {
            let alone = alone();
            let (reader, writer): (OwnedFd, OwnedFd) = if what == "pipe" {
                let (reader, writer) = io::pipe().unwrap();
                (reader.into(), writer.into())
            } else {
                // Some programs connect their children with sockets.
                let (reader, writer) = UnixStream::pair().unwrap();
                (reader.into(), writer.into())
            };
            let mut child = frames(home.path(), &[]).stdout(writer).spawn().unwrap();
            drop(alone);
            let mut reader = fs::File::from(reader);
            if read_first {
                reader.read_exact(&mut [0]).unwrap();
            }
            drop(reader);
            ends(&mut child, what);
        }
    }
}

#[test]
fn signals_end_the_stream_even_when_nobody_reads() {
    let home = tempdir().unwrap();
    for signal in [Signal::TERM, Signal::INT, Signal::HUP] {
        for is_full in [false, true] {
            let alone = alone();
            let (reader, mut writer) = io::pipe().unwrap();
            if is_full {
                // Fill the pipe, so that the first write blocks.
                rustix::io::ioctl_fionbio(&writer, true).unwrap();
                while writer.write(&[b' '; 512]).is_ok() {}
                rustix::io::ioctl_fionbio(&writer, false).unwrap();
            }
            let mut child = frames(home.path(), &[]).stdout(writer).spawn().unwrap();
            drop(alone);
            if is_full {
                thread::sleep(Duration::from_millis(300));
                assert!(child.try_wait().unwrap().is_none());
            } else {
                (&reader).read_exact(&mut [0]).unwrap();
            }
            kill_process(Pid::from_child(&child), signal).unwrap();
            ends(&mut child, &format!("{signal:?}, full: {is_full}"));
        }
    }
}

#[test]
fn the_stream_ends_with_its_parent_although_stdout_stays_open() {
    let home = tempdir().unwrap();
    let alone = alone();
    let mut parent = Command::new("/bin/sh")
        .args(["-c", "\"$0\" frames & read -r _"])
        .arg(env!("CARGO_BIN_EXE_buddy"))
        .env("BUDDY_HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(alone);
    let messages = read_in_background(parent.stdout.take().unwrap());
    messages.recv_timeout(LIMIT).expect("no message");
    drop(parent.stdin.take());
    parent.wait().unwrap();
    // The channel closes once the last process that holds the pipe is gone.
    let left = Instant::now();
    while messages.recv_timeout(PROMPT).is_ok() {
        assert!(left.elapsed() < PROMPT, "still running");
    }
    assert!(left.elapsed() < PROMPT, "still running");
}
