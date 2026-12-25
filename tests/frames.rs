//! Runs the real binary to check the stream of `buddy frames`.
#![cfg(unix)]

mod sheet;

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD};
use image_webp::{ColorType, WebPEncoder};
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Value, json};
use tempfile::tempdir;

use sheet::{install, png, sheet_size};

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

    fn level(&self) -> Value {
        self.wait_for("a level", |m| m["type"] == "level")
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
fn renaming_this_device_changes_its_bottles_in_a_running_stream() {
    const DEVICE: &str = "00000000-0000-4000-8000-0000000000dd";
    let home = tempdir().unwrap();
    let home = home.path();
    fs::write(home.join("device-id"), DEVICE).unwrap();
    record(home, DEVICE, "s1", "needs_you", now());
    record(home, "other", "s2", "finished", now());
    let stream = Stream::start(home, &[]);
    let expect = |own: &str| {
        let state = stream.state();
        let text = |i: usize| {
            state["bottles"][i]["lines"][1]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(text(0), format!("web · {own} — waiting for you · just now"));
        assert_eq!(text(1), "web · other-label — finished · just now");
    };
    expect("device-0000");
    for name in ["desk", "studio"] {
        fs::write(home.join("device-name.new"), name).unwrap();
        fs::rename(home.join("device-name.new"), home.join("device-name")).unwrap();
        expect(name);
    }
}

#[test]
fn a_stream_that_starts_while_a_session_waits_waves_at_once() {
    let home = tempdir().unwrap();
    record(home.path(), "own", "s", "needs_you", now());
    assert!(is_waving(&Stream::start(home.path(), &[]).next()));
}

#[test]
fn a_state_lists_the_longest_wait_and_then_the_latest_finish() {
    for (one, other) in [("a", "b"), ("b", "a")] {
        let home = tempdir().unwrap();
        let start = now();
        for (device, session, kind, minutes) in [
            (one, "s1", "finished", 600),
            (one, "s2", "finished", 1),
            (one, "s3", "needs_you", 2),
            (other, "s4", "finished", 30),
            (other, "s5", "needs_you", 20),
        ] {
            let at = start - minutes * 60_000;
            record(home.path(), device, session, kind, at);
        }
        let state = Stream::start(home.path(), &[]).state();
        let bottles = state["bottles"].as_array().unwrap();
        let ages = bottles
            .iter()
            .map(|bottle| (start - bottle["at"].as_u64().unwrap()) / 60_000);
        assert_eq!(ages.collect::<Vec<_>>(), [20, 2, 1, 30, 600]);
    }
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
fn the_level_is_sent_at_the_start_and_when_xp_changes_and_a_rise_once() {
    let home = tempdir().unwrap();
    let home = home.path();
    for session in 0..9 {
        record(home, "own", &format!("s{session}"), "finished", now());
    }
    let message = |level: u64, xp: u64, level_xp: u64, next_level_xp: u64, rose: bool| {
        json!({
            "v": 1, "type": "level", "level": level, "xp": xp, "level_xp": level_xp,
            "next_level_xp": next_level_xp, "rose": rose,
        })
    };
    let stream = Stream::start(home, &[]);
    assert_eq!(stream.level(), message(1, 90, 0, 100, false));
    record(home, "own", "s9", "finished", now());
    assert_eq!(stream.level(), message(2, 100, 100, 300, true));

    // An event without XP changes the state alone, and a session that waits is told as ever.
    record(home, "own", "ask", "needs_you", now());
    let next = stream.wait_for("news", |m| {
        m["type"] != "frame" && m["bottles"][0]["urgent"] != false
    });
    assert_eq!(
        (&next["type"], &next["waiting"]),
        (&json!("state"), &json!(1))
    );
    record(home, "own", "ask", "working", now());
    assert_eq!(stream.level(), message(2, 115, 100, 300, false));

    // The log of another device arrives as a whole and skips a level.
    let events = home.join("events");
    let elsewhere = tempdir().unwrap();
    for session in 0..50 {
        record(
            elsewhere.path(),
            "other",
            &format!("s{session}"),
            "finished",
            now(),
        );
    }
    fs::copy(
        elsewhere.path().join("events/other.jsonl"),
        events.join(".other.new"),
    )
    .unwrap();
    fs::rename(events.join(".other.new"), events.join("other.jsonl")).unwrap();
    assert_eq!(stream.level(), message(4, 615, 600, 1000, true));

    // For a new stream, that is where it starts.
    let later = Stream::start(home, &[]);
    assert_eq!(later.level(), message(4, 615, 600, 1000, false));
}

/// Puts the log of a device with this hatch into the data directory, as a sync does.
fn hatch(home: &Path, device: &str, at: u64, name: &str, species: &str) {
    let events = home.join("events");
    fs::create_dir_all(&events).unwrap();
    let event = json!({
        "v": 1, "id": name, "device": device, "device_label": "desk", "at": at,
        "host": "", "session": "", "project": "", "kind": "hatched",
        "buddy": "00000000-0000-4000-8000-00000000000b", "name": name, "species": species,
    });
    let draft = events.join(format!(".{device}.new"));
    fs::write(&draft, format!("{event}\n")).unwrap();
    fs::rename(draft, events.join(format!("{device}.jsonl"))).unwrap();
}

/// Which species a frame shows, by the color of its body.
fn species_in(frame: &Value) -> &'static str {
    let pixels = decode(frame).concat();
    let skins = [
        ("sprout", [142, 208, 128, 255]),
        ("ember", [240, 132, 78, 255]),
        ("pebble", [178, 134, 100, 255]),
    ];
    let shown = skins.iter().find(|(_, skin)| pixels.contains(skin));
    shown.expect("no known species").0
}

fn named(name: Value) -> Value {
    json!({"v": 1, "type": "buddy", "name": name})
}

#[test]
fn the_hatched_buddy_gives_its_name_and_the_species_unless_one_was_asked_for() {
    let home = tempdir().unwrap();
    let home = home.path();
    hatch(home, "other", 5, "Momo", "ember");
    for (args, species) in [
        (&[][..], "ember"),
        (&["--species", "pebble"], "pebble"),
        // Also when it is the one that is shown before any hatch.
        (&["--species", "sprout"], "sprout"),
    ] {
        let stream = Stream::start(home, args);
        assert_eq!(species_in(&stream.next()), species);
        assert_eq!(stream.next(), named(json!("Momo")));
        assert_eq!(stream.next()["type"], "level");
        assert_eq!(stream.next()["type"], "state");
    }
}

#[test]
fn a_hatch_that_arrives_changes_a_running_stream() {
    let home = tempdir().unwrap();
    let home = home.path();
    let stream = Stream::start(home, &[]);
    let explicit = Stream::start(home, &["--species=pebble"]);
    // Without a hatch there is no line about it.
    for (stream, species) in [(&stream, "sprout"), (&explicit, "pebble")] {
        assert_eq!(species_in(&stream.next()), species);
        assert_eq!(stream.next()["type"], "level");
        assert_eq!(stream.next()["type"], "state");
    }
    let expect = |name: Value, species: &str| {
        let is_new = |m: &Value| m["type"] == "buddy";
        let asked = Instant::now();
        assert_eq!(stream.wait_for("the name", is_new), named(name.clone()));
        assert!(asked.elapsed() < Duration::from_secs(1));
        let frame = stream.wait_for("a frame", |m| m["type"] == "frame");
        assert_eq!(species_in(&frame), species);
        assert_eq!(explicit.wait_for("the name", is_new), named(name));
        let frame = explicit.wait_for("a frame", |m| m["type"] == "frame");
        assert_eq!(species_in(&frame), "pebble");
    };
    hatch(home, "late", 9, "Late", "ember");
    expect(json!("Late"), "ember");
    // An earlier one of another device takes its place.
    hatch(home, "early", 5, "Early", "sprout");
    expect(json!("Early"), "sprout");
    fs::remove_file(home.join("events/early.jsonl")).unwrap();
    expect(json!("Late"), "ember");
    fs::remove_file(home.join("events/late.jsonl")).unwrap();
    expect(Value::Null, "sprout");
}

#[test]
fn a_rename_changes_the_name_in_a_running_stream() {
    let home = tempdir().unwrap();
    let home = home.path();
    hatch(home, "other", 5, "Momo", "ember");
    let stream = Stream::start(home, &[]);
    let is_name = |m: &Value| m["type"] == "buddy";
    assert_eq!(stream.wait_for("a name", is_name), named(json!("Momo")));
    for name in ["Kiki", "Momo"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
        command.args(["rename", name]).env("BUDDY_HOME", home);
        let output = {
            let _alone = alone();
            command.output().unwrap()
        };
        assert!(output.status.success());
        let asked = Instant::now();
        assert_eq!(stream.wait_for("a name", is_name), named(json!(name)));
        assert!(asked.elapsed() < Duration::from_secs(1));
    }
}

#[test]
fn a_pet_of_the_users_own_stays_and_takes_the_name() {
    let home = tempdir().unwrap();
    let home = home.path();
    install(
        home,
        "own-pet",
        "sheet.png",
        &png(&draw_sheet(&[1; 9]), sheet_size(9)),
    );
    hatch(home, "other", 5, "Momo", "ember");
    let stream = Stream::start(home, &["--pet=own-pet"]);
    let types: Vec<Value> = (0..5).map(|_| stream.next()["type"].clone()).collect();
    assert_eq!(types, ["picture", "show", "buddy", "level", "state"]);
    // If it cannot be read, the hatched species stands in for it.
    let stream = Stream::start(home, &["--pet=nowhere"]);
    assert_eq!(stream.next()["type"], "notice");
    assert_eq!(species_in(&stream.next()), "ember");
}

/// A small sheet of a pet that can be read.
fn good_sheet() -> Vec<u8> {
    png(&draw_sheet(&[1; 9]), sheet_size(9))
}

#[test]
fn without_a_choice_the_only_readable_pet_is_sent() {
    let home = tempdir().unwrap();
    let home = home.path();
    hatch(home, "other", 5, "Momo", "ember");
    let first = |args: &[&str]| Stream::start(home, args).next();
    // What is there but no pet changes nothing, and nobody asked, so there is no line about it.
    fs::create_dir(home.join("pets")).unwrap();
    assert_eq!(species_in(&first(&[])), "ember");
    fs::write(home.join("pets/notes.txt"), "").unwrap();
    install(home, "a-broken-one", "sheet.png", b"no picture");
    install(home, "not an id", "sheet.png", &good_sheet());
    assert_eq!(species_in(&first(&[])), "ember");

    install(home, "mine", "sheet.png", &good_sheet());
    assert_eq!(first(&[])["type"], "picture");
    // Every mod from before this asks for a species, so it goes on getting frames.
    assert_eq!(species_in(&first(&["--species=pebble"])), "pebble");

    install(home, "other", "sheet.png", &good_sheet());
    assert_eq!(species_in(&first(&[])), "ember");
    assert_eq!(first(&["--pet=other"])["type"], "picture");
}

#[test]
fn a_reader_that_skips_what_it_does_not_know_misses_nothing_else() {
    let home = tempdir().unwrap();
    record(home.path(), "own", "s", "finished", now());
    let stream = Stream::start(home.path(), &[]);
    let known = || {
        stream.wait_for("a known type", |m| {
            m["type"] == "frame" || m["type"] == "state"
        })
    };
    let start: Vec<Value> = (0..5).map(|_| known()).collect();
    assert!(start.iter().all(|m| m["v"] == 1));
    for frame in start.iter().filter(|m| m["type"] == "frame") {
        decode(frame);
    }
    let states: Vec<_> = start.iter().filter(|m| m["type"] == "state").collect();
    assert_eq!(states.len(), 1);
    // Nothing about the level is in the state, so its shape is the old one.
    let keys: Vec<_> = states[0].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["v", "type", "waiting", "working", "bottles"]);
}

#[test]
fn only_changes_are_sent() {
    let home = tempdir().unwrap();
    record(home.path(), "own", "s", "needs_you", now());
    let stream = Stream::start(home.path(), &[]);
    thread::sleep(Duration::from_secs(2));
    let (frames, others): (Vec<_>, Vec<_>) = stream
        .messages
        .try_iter()
        .partition(|m| m["type"] == "frame");
    let types: Vec<_> = others.iter().map(|m| &m["type"]).collect();
    assert_eq!(types, ["level", "state"]);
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

/// A sheet with this many frames in each row. A frame is a block 60 pixels wide and 80 high that starts
/// at 30, 100. Its red tells the row, its green the column, its blue runs down and the alpha of its left
/// half is low.
fn draw_sheet(counts: &[usize]) -> Vec<u8> {
    let (width, height) = sheet_size(counts.len());
    let pixel = |i: u32| {
        let (x, y) = (i % width, i / width);
        let (row, column) = (y / 208, x / 192);
        let (x, y) = (x % 192, y % 208);
        let is_drawn = (30..90).contains(&x) && (100..180).contains(&y);
        if !is_drawn || column as usize >= counts[row as usize] {
            return [0; 4];
        }
        let alpha = if x < 60 { 128 } else { 255 };
        [row as u8 * 10, column as u8 * 10, y as u8, alpha]
    };
    (0..width * height).flat_map(pixel).collect()
}

fn webp(pixels: &[u8], (width, height): (u32, u32)) -> Vec<u8> {
    let mut file = Vec::new();
    WebPEncoder::new(&mut file)
        .encode(pixels, width, height, ColorType::Rgba8)
        .unwrap();
    file
}

/// Row and column of a picture made by `draw_sheet`, after checking all of it.
fn origin(picture: &Value) -> (u8, u8) {
    let size = (&picture["width"], &picture["height"]);
    assert_eq!(size, (&json!(60), &json!(80)), "the margin is still there");
    let bytes = STANDARD
        .decode(picture["pixels"].as_str().unwrap())
        .unwrap();
    assert_eq!(bytes.len(), 60 * 80 * 4);
    let (row, column) = (bytes[0] / 10, bytes[1] / 10);
    for (i, pixel) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let alpha = if i % 60 < 30 { 128 } else { 255 };
        let blue = 100 + (i / 60) as u8;
        assert_eq!(*pixel, [row * 10, column * 10, blue, alpha]);
    }
    (row, column)
}

#[test]
fn a_pet_plays_the_row_of_the_state_and_sends_each_picture_once() {
    let mut counts = vec![8; 11];
    (counts[0], counts[6], counts[7], counts[8]) = (3, 2, 4, 1);
    let (pixels, size) = (draw_sheet(&counts), sheet_size(11));
    for (name, file) in [
        ("sheet.png", png(&pixels, size)),
        ("sheet.webp", webp(&pixels, size)),
    ] {
        let home = tempdir().unwrap();
        let home = home.path();
        install(home, "own-pet", name, &file);
        let stream = Stream::start(home, &["--pet=own-pet"]);
        let mut known = HashMap::new();
        // Shown frames in order, until the wanted number of a row has appeared.
        let mut play = |row: u8, count: usize| {
            let mut columns = Vec::new();
            let deadline = Instant::now() + LIMIT;
            while columns.len() < count {
                assert!(Instant::now() < deadline, "{name}: row {row} never played");
                let message = stream.next();
                assert_eq!(message["v"], 1);
                match message["type"].as_str().unwrap() {
                    "picture" => {
                        let id = message["id"].as_u64().unwrap();
                        let twice = known.insert(id, origin(&message));
                        assert!(twice.is_none(), "picture {id} was sent again");
                    }
                    "show" => {
                        let id = message["picture"].as_u64().unwrap();
                        let (from, column) = known[&id];
                        if from == row {
                            columns.push(column);
                        }
                    }
                    "level" | "state" => {}
                    other => panic!("{name}: unexpected {other}"),
                }
            }
            columns
        };
        assert_eq!(play(0, 4), [0, 1, 2, 0]);
        record(home, "own", "busy", "working", now());
        assert_eq!(play(7, 5), [0, 1, 2, 3, 0]);
        record(home, "own", "done", "finished", now());
        assert_eq!(play(8, 1), [0]);
        record(home, "own", "stuck", "needs_you", now());
        assert_eq!(play(6, 3), [0, 1, 0]);
    }
}

#[test]
fn a_session_does_not_see_its_own_finished_bottle() {
    const OWN: &str = "00000000-0000-4000-8000-0000000000aa";
    const DEVICE: &str = "00000000-0000-4000-8000-0000000000dd";
    let home = tempdir().unwrap();
    let home = home.path();
    install(
        home,
        "own",
        "s.png",
        &png(&draw_sheet(&[1; 9]), sheet_size(9)),
    );
    fs::write(home.join("device-id"), DEVICE).unwrap();
    record(home, DEVICE, OWN, "finished", now());
    let from = format!("--from={OWN}");
    let inside = Stream::start(home, &["--pet=own", &from]);
    // The row of a frame is its red, by tens.
    let row = |stream: &Stream| {
        let picture = stream.wait_for("a picture", |m| m["type"] == "picture");
        STANDARD
            .decode(picture["pixels"].as_str().unwrap())
            .unwrap()[0]
            / 10
    };
    assert_eq!(row(&inside), 0);
    assert_eq!(inside.state()["bottles"], json!([]));
    let outside = Stream::start(home, &["--pet=own"]);
    assert_eq!(outside.state()["bottles"].as_array().unwrap().len(), 1);

    // The bottle of a copy resumed on another device is listed alone, and the pet looks at it.
    record(home, "other", OWN, "finished", now());
    assert_eq!(row(&inside), 8);
    assert_eq!(inside.state()["bottles"].as_array().unwrap().len(), 1);

    // Waiting for the user is news in the session itself too.
    record(home, DEVICE, OWN, "needs_you", now());
    let state = inside.state();
    assert_eq!(state["waiting"], 1);
    assert_eq!(state["bottles"].as_array().unwrap().len(), 2);

    let refused = frames(home, &["--from=s1"]).output().unwrap();
    assert_eq!(refused.status.code(), Some(2));
}

#[test]
fn a_session_without_a_device_id_hides_nothing_and_creates_no_file() {
    const OWN: &str = "--from=00000000-0000-4000-8000-0000000000aa";
    let home = tempdir().unwrap();
    let stream = Stream::start(home.path(), &[OWN]);
    assert_eq!(stream.state()["bottles"], json!([]));
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);

    // Logs of other devices alone do not make it need an ID either.
    record(home.path(), "other", &OWN[7..], "finished", now());
    assert_eq!(stream.state()["bottles"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1);
}

#[test]
fn a_pet_that_cannot_be_read_leaves_the_species_and_a_notice() {
    let home = tempdir().unwrap();
    let home = home.path();
    let good = png(&draw_sheet(&[1; 9]), sheet_size(9));
    let small = png(&[9; 64 * 64 * 4], (64, 64));
    // Says that it is enormous.
    let mut huge = Vec::new();
    let header = png::Encoder::new(&mut huge, 1536, 208 * 1_000_000).write_header();
    header
        .unwrap()
        .write_chunk(png::chunk::IDAT, &[0; 9])
        .unwrap();
    let empty = png(&draw_sheet(&[0; 9]), sheet_size(9));
    let eight_rows = png(&draw_sheet(&[1; 8]), sheet_size(8));
    for (id, sheet) in [
        ("text", b"not a picture".as_slice()),
        ("cut", &good[..good.len() / 2]),
        ("small", &small),
        ("huge", &huge),
        ("empty", &empty),
        ("eight-rows", &eight_rows),
    ] {
        install(home, id, "sheet.png", sheet);
    }
    let manifest = |id: &str, text: String| {
        install(home, id, "sheet.png", &good);
        fs::write(home.join("pets").join(id).join("pet.json"), text).unwrap();
    };
    manifest("broken", "{".into());
    manifest("pathless", "{}".into());
    manifest("endless", " ".repeat(100_000));
    let path = |path: &str| json!({ "spritesheetPath": path }).to_string();
    fs::write(home.join("outside.png"), &good).unwrap();
    manifest("above", path("../../outside.png"));
    manifest("absolute", path(home.join("outside.png").to_str().unwrap()));
    manifest("linked", path("link.png"));
    symlink(home.join("outside.png"), home.join("pets/linked/link.png")).unwrap();
    manifest("folder", path("."));
    manifest("lost", path("nowhere.png"));

    for (id, why) in [
        ("text", "damaged"),
        ("cut", "damaged"),
        ("small", "wrong size"),
        ("huge", "wrong size"),
        ("empty", "idle row is empty"),
        ("eight-rows", "wrong size"),
        ("broken", "spritesheetPath"),
        ("pathless", "spritesheetPath"),
        ("endless", "too large"),
        ("above", "outside its folder"),
        ("absolute", "outside its folder"),
        ("linked", "outside its folder"),
        ("folder", "not a file"),
        ("lost", "is missing"),
        ("unknown", "pet.json is missing"),
        ("../pets/text", "an ID has only"),
        ("-x", "pet.json is missing"),
        ("", "an ID has only"),
    ] {
        let stream = Stream::start(home, &[&format!("--pet={id}"), "--species=ember"]);
        let notice = stream.next();
        assert_eq!(notice["type"], "notice", "{id}");
        let text = notice["text"].as_str().unwrap();
        assert!(text.contains(why), "{id}: {text}");
        assert!(!text.contains(['\n', '/']), "{id}: {text}");
        assert!(is_calm(&stream.next()), "{id}");
        assert_eq!(stream.next()["type"], "level", "{id}");
        assert_eq!(stream.next()["type"], "state", "{id}");
    }
}

/// The color of the "z"s in a stream.
const NAP: [u8; 4] = [146, 130, 214, 255];

#[test]
fn a_species_naps_despite_bottles_until_something_happens() {
    let home = tempdir().unwrap();
    let is_nap = |m: &Value| m["type"] == "frame" && decode(m).concat().contains(&NAP);
    let is_awake = |m: &Value| m["type"] == "frame" && !decode(m).concat().contains(&NAP);
    record(home.path(), "b", "old", "finished", now() - 11 * 60_000);
    let stream = Stream::start(home.path(), &[]);
    assert!(is_nap(&stream.next()));
    let state = stream.state();
    assert_eq!(state["bottles"].as_array().unwrap().len(), 1);
    record(home.path(), "c", "new", "ended", now());
    stream.wait_for("a frame without a nap", is_awake);
    record(home.path(), "c", "new", "needs_you", now());
    stream.wait_for("a wave", is_waving);
}

#[test]
fn a_pet_naps_in_pictures_that_are_sent_once() {
    let home = tempdir().unwrap();
    // A head on a wide body, with a feeler that leaves room above it.
    let size = sheet_size(9);
    let pixel = |i: u32| {
        let (x, y) = (i % size.0 % 192, i / size.0 % 208);
        let is_block = (60..90).contains(&x) && (100..150).contains(&y)
            || (10..150).contains(&x) && (150..180).contains(&y);
        let is_feeler = (70..73).contains(&x) && (10..100).contains(&y);
        let is_drawn = i % size.0 < 192 && (is_block || is_feeler);
        let row = (i / size.0 / 208) as u8;
        if is_drawn {
            [row * 10, 0, 0, 255]
        } else {
            [0; 4]
        }
    };
    let pixels: Vec<u8> = (0..size.0 * size.1).flat_map(pixel).collect();
    install(home.path(), "blocks", "sheet.png", &png(&pixels, size));
    record(home.path(), "b", "old", "finished", now() - 11 * 60_000);
    let stream = Stream::start(home.path(), &[]);
    let mut sent = Vec::new();
    let mut shown = Vec::new();
    while shown.len() < 3 {
        let message = stream.next();
        match message["type"].as_str().unwrap() {
            "picture" => sent.push(message["id"].clone()),
            "show" => shown.push(message["picture"].clone()),
            _ => {}
        }
    }
    // Two letters, and then only the lower one.
    assert_eq!(sent.len(), 2);
    assert_eq!(sent, shown[..2]);
    assert_eq!(shown[2], shown[0]);
    // Awake, it shows what it has not sent yet.
    record(home.path(), "c", "new", "working", now());
    stream.wait_for("another picture", |m| m["type"] == "picture");
}
