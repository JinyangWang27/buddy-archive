//! Runs the real binary to check `buddy watch` in a terminal and in pipes, and `buddy open`.
#![cfg(unix)]

mod rex_home;
mod sheet;
mod terminal;

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::process::{Pid, Signal, kill_process, test_kill_process};
use rustix::termios::{LocalModes, tcgetattr};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use rex_home::{REX_IN_HOME, move_rex_home};
use sheet::{install, png, sheet_size};
use terminal::{LIMIT, read_in_background, spawn, spawn_sized, wait, wait_for};

#[test]
fn signals_restore_the_terminal() {
    // The start of a key without its end keeps the input library from returning to the loop.
    for (signal, keys) in [
        (Signal::TERM, ""),
        (Signal::HUP, ""),
        (Signal::INT, ""),
        (Signal::TERM, "\x1b["),
        (Signal::HUP, "\x1b["),
        (Signal::INT, "\x1b["),
    ] {
        let home = tempdir().unwrap();
        let (mut child, tty, mut master) = watch_in_terminal(home.path());
        let output = read_in_background(master.try_clone().unwrap());
        let entered = wait_for(&output, b"\x1b[?1049h");
        if !keys.is_empty() {
            master.write_all(keys.as_bytes()).unwrap();
            // Time enough to read it.
            thread::sleep(Duration::from_millis(300));
        }
        kill_process(Pid::from_child(&child), signal).unwrap();
        let status = wait(&mut child);

        assert!(
            entered,
            "{signal:?} {keys:?}: never drew the full-screen view"
        );
        assert!(status.success(), "{signal:?} {keys:?}: {status}");
        assert!(
            wait_for(&output, b"\x1b[?1049l"),
            "{signal:?} {keys:?}: stayed in the full-screen view"
        );
        let modes = tcgetattr(&tty).unwrap().local_modes;
        assert!(
            modes.contains(LocalModes::ICANON | LocalModes::ECHO),
            "{signal:?} {keys:?}: stayed in raw mode"
        );
    }
}

#[test]
fn a_closed_terminal_ends_the_view() {
    // With a controlling terminal the system also sends SIGHUP.
    for (controlling, drawing) in [(false, false), (false, true), (true, false), (true, true)] {
        let home = tempdir().unwrap();
        let path = home.path().join("no-commands");
        let (mut child, _tty, master) = spawn_watch(home.path(), &path, controlling);
        let output = read_in_background(master.try_clone().unwrap());
        let entered = wait_for(&output, b"\x1b[?1049h");
        if !drawing {
            // Time enough to finish the first frame. Then the view waits for keys.
            thread::sleep(Duration::from_millis(100));
        }
        let closed = Instant::now();
        // The background reader lets go of its copy with the next frame.
        drop((master, output));
        let status = wait(&mut child);

        assert!(entered, "never drew the full-screen view");
        assert!(status.success(), "{controlling} {drawing}: {status}");
        let took = closed.elapsed();
        assert!(
            took < Duration::from_secs(2),
            "{controlling} {drawing}: {took:?}"
        );
    }
}

#[test]
fn enter_opens_the_most_urgent_bottle() {
    let home = tempdir().unwrap();
    leave_bottles(home.path());
    let (mut child, _tty, mut master) = watch_in_terminal(home.path());
    let output = read_in_background(master.try_clone().unwrap());
    let entered = wait_for(&output, b"\x1b[?1049h");
    master.write_all(b"\r").unwrap();
    let told = wait_for(&output, "buddy — waiting for you · 2m ago".as_bytes());
    master.write_all(b"q").unwrap();
    let status = wait(&mut child);

    assert!(entered, "never drew the full-screen view");
    assert!(told, "never showed the text of the bottle");
    assert!(status.success(), "{status}");
    let device = fs::read_to_string(home.path().join("device-id")).unwrap();
    let log = home.path().join(format!("events/{device}.jsonl"));
    let log = fs::read_to_string(log).unwrap();
    assert_eq!(log.lines().count(), 1, "{log}");
    assert!(log.contains(r#""kind":"opened","bottle":"ask""#), "{log}");
    assert_eq!(
        report(home.path()),
        "claude · web · laptop — finished · 2m ago\n"
    );
}

#[test]
fn text_fallback_lists_bottles_without_opening_them() {
    let home = tempdir().unwrap();
    let sunshine = "Levey is enjoying the sunshine on the beach.\n";
    assert_eq!(report(home.path()), sunshine);
    leave_bottles(home.path());
    let bottles = "claude · buddy · laptop — waiting for you · 2m ago\n\
                   claude · web · laptop — finished · 2m ago\n";
    assert_eq!(report(home.path()), bottles);
    assert_eq!(report(home.path()), bottles);
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1);
}

/// Hatches a Buddy on another device, at a time that makes later ones count for nothing.
fn hatch(home: &Path, name: &str, species: &str) {
    let events = home.join("events");
    fs::create_dir_all(&events).unwrap();
    let event = json!({
        "v": 1, "id": name, "device": "elsewhere", "device_label": "desk", "at": 1,
        "host": "", "session": "", "project": "", "kind": "hatched",
        "buddy": OWN, "name": name, "species": species,
    });
    fs::write(events.join("elsewhere.jsonl"), format!("{event}\n")).unwrap();
}

#[test]
fn text_fallback_names_the_hatched_buddy() {
    let home = tempdir().unwrap();
    hatch(home.path(), "Momo", "ember");
    let sunshine = "Momo is enjoying the sunshine on the beach.\n";
    assert_eq!(report(home.path()), sunshine);
    // An invalid one is none.
    hatch(home.path(), "a\u{1b}[2J", "ember");
    let sunshine = "Levey is enjoying the sunshine on the beach.\n";
    assert_eq!(report(home.path()), sunshine);
}

#[test]
fn the_view_draws_the_hatched_species_unless_another_was_asked_for() {
    // The color of each body, softened as in every small pane.
    const EMBER: &[u8] = b"2;214;122;77";
    const PEBBLE: &[u8] = b"2;160;123;94";
    for (hatched, args, expected) in [
        (false, &[][..], SPROUT),
        (true, &[], EMBER),
        (true, &["--species", "pebble"], PEBBLE),
        (true, &["--species", "sprout"], SPROUT),
    ] {
        let home = tempdir().unwrap();
        let home = home.path();
        if hatched {
            hatch(home, "Momo", "ember");
        }
        let (mut child, _tty, mut master) =
            spawn_watch_with(home, &home.join("no-commands"), args, false);
        let output = read_in_background(master.try_clone().unwrap());
        assert!(wait_for(&output, expected), "{hatched} {args:?}");
        if !hatched {
            // One that arrives while the view is open, as with a sync.
            hatch(home, "Momo", "ember");
            assert!(wait_for(&output, EMBER), "never changed");
        }
        master.write_all(b"q").unwrap();
        assert!(wait(&mut child).success());
    }
}

/// A sheet with one frame in each row, or two in the idle one. Each is a block in the `color` of its row.
fn block_sheet(tint: u8) -> Vec<u8> {
    let (width, height) = sheet_size(9);
    let pixel = |i: u32| {
        let (x, y) = (i % width, i / width);
        let (row, column) = ((y / 208) as u8, x / 192);
        let is_drawn = (50..150).contains(&(x % 192)) && (60..180).contains(&(y % 208));
        if !is_drawn || column > u32::from(row == 0) {
            return [0; 4];
        }
        let [r, g, b] = color(row, column as u8, tint);
        [r, g, b, 255]
    };
    let pixels: Vec<u8> = (0..width * height).flat_map(pixel).collect();
    png(&pixels, (width, height))
}

fn color(row: u8, column: u8, tint: u8) -> [u8; 3] {
    [255, row * 20 + column * 10, tint]
}

/// How the terminal is told a color, in a quiet pane or on the full beach.
fn code([r, g, b]: [u8; 3], is_quiet: bool) -> Vec<u8> {
    let [r, g, b] = [r, g, b].map(f32::from);
    let average = (r + g + b) / 3.0;
    let shown = |v: f32| match is_quiet {
        true => ((v + (average - v) * 0.08) * 0.92) as u8,
        false => v as u8,
    };
    format!("2;{};{};{}", shown(r), shown(g), shown(b)).into_bytes()
}

/// `buddy watch` in a terminal of this size that belongs to no terminal program.
fn watch_sized(home: &Path, args: &[&str], size: (u16, u16)) -> (Child, File, File) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
    command
        .arg("watch")
        .args(args)
        .env("BUDDY_HOME", home)
        .env("BUDDY_TIME", "12:00")
        .env("HOME", home)
        .env("PATH", home.join("no-commands"));
    for name in ["TERM_PROGRAM", "REX_BLOCK", "TMUX_PANE", "CMUX_SURFACE_ID"] {
        command.env_remove(name);
    }
    spawn_sized(command, false, size)
}

/// Everything the view writes in its first moment and after `q`.
fn all_output(home: &Path, args: &[&str], size: (u16, u16)) -> String {
    let (mut child, tty, mut master) = watch_sized(home, args, size);
    let output = read_in_background(master.try_clone().unwrap());
    let mut seen = Vec::new();
    let mut read_until = |done: &dyn Fn(&[u8]) -> bool| {
        let deadline = Instant::now() + LIMIT;
        while !done(&seen) {
            let left = deadline.saturating_duration_since(Instant::now());
            match output.recv_timeout(left) {
                Ok(byte) => seen.push(byte),
                Err(_) => break,
            }
        }
    };
    // The cursor is hidden after the first frame.
    let is_drawn = |seen: &[u8]| seen.len() > 1000 && seen.ends_with(b"\x1b[?25l");
    read_until(&is_drawn);
    master.write_all(b"q").unwrap();
    assert!(wait(&mut child).success(), "{args:?}");
    drop(tty);
    let rest = Instant::now() + Duration::from_millis(200);
    read_until(&|_| Instant::now() > rest);
    String::from_utf8_lossy(&seen).into_owned()
}

const SPROUT: &[u8] = b"2;131;187;120";

#[test]
fn the_only_pet_of_the_users_own_is_drawn_in_every_size() {
    let home = tempdir().unwrap();
    let home = home.path();
    install(home, "mine", "sheet.png", &block_sheet(200));
    // It is on, or the strip would leave at once.
    let on = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .args(["strip", "on"])
        .env("BUDDY_HOME", home)
        .env("HOME", home)
        .output()
        .unwrap();
    assert!(on.status.success());
    for (args, size) in [
        (&["--strip"][..], (80, 8)),
        (&[], (40, 10)),
        (&[], (79, 24)),
        (&[], (80, 23)),
        (&[], (80, 24)),
        (&[], (120, 50)),
    ] {
        let is_quiet = size.0 < 80 || size.1 < 24;
        let (mut child, _tty, mut master) = watch_sized(home, args, size);
        let output = read_in_background(master.try_clone().unwrap());
        // Both frames of the idle row, which are a quarter of a second each, then the first one again.
        for column in [0, 1, 0] {
            let wanted = code(color(0, column, 200), is_quiet);
            assert!(wait_for(&output, &wanted), "{args:?} {size:?}: {column}");
        }
        master.write_all(b"q").unwrap();
        assert!(wait(&mut child).success());
    }
}

#[test]
fn a_pet_of_the_users_own_takes_the_row_of_the_state() {
    let home = tempdir().unwrap();
    let home = home.path();
    install(home, "mine", "sheet.png", &block_sheet(200));
    let (mut child, _tty, mut master) = watch_sized(home, &[], (80, 8));
    let output = read_in_background(master.try_clone().unwrap());
    let shows = |row| wait_for(&output, &code(color(row, 0, 200), true));
    assert!(shows(0));
    let events = home.join("events");
    fs::create_dir_all(&events).unwrap();
    let mut log = String::new();
    for (kind, row) in [("working", 7), ("finished", 8), ("needs_you", 6)] {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let event = json!({
            "v": 1, "id": kind, "device": "elsewhere", "device_label": "desk", "at": at.as_millis() as u64,
            "host": "claude", "session": kind, "project": "p", "kind": kind,
        });
        log += &format!("{event}\n");
        fs::write(events.join("elsewhere.jsonl"), &log).unwrap();
        assert!(shows(row), "{kind}");
    }
    master.write_all(b"q").unwrap();
    assert!(wait(&mut child).success());
}

#[test]
fn a_strip_shows_a_nap_until_something_happens() {
    let home = tempdir().unwrap();
    let home = home.path();
    install(home, "mine", "sheet.png", &block_sheet(200));
    let events = home.join("events");
    fs::create_dir_all(&events).unwrap();
    let record = |device: &str, kind: &str, minutes: u64| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let event = json!({
            "v": 1, "id": kind, "device": device, "device_label": "desk",
            "at": now.as_millis() as u64 - minutes * 60_000,
            "host": "claude", "session": kind, "project": "p", "kind": kind,
        });
        fs::write(events.join(format!("{device}.jsonl")), format!("{event}\n")).unwrap();
    };
    record("elsewhere", "finished", 11);
    let (mut child, _tty, mut master) = watch_sized(home, &[], (80, 8));
    let output = read_in_background(master.try_clone().unwrap());
    // The letters, which come before the review row that the bottle would select.
    assert!(wait_for(&output, &code([44, 62, 58], true)));
    record("third", "ended", 0);
    assert!(wait_for(&output, &code(color(8, 0, 200), true)));
    master.write_all(b"q").unwrap();
    assert!(wait(&mut child).success());
}

#[test]
fn the_size_decides_about_the_journal_and_not_the_strip() {
    let home = tempdir().unwrap();
    let home = home.path();
    // It is on, or the strip would leave at once.
    let on = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .args(["strip", "on"])
        .env("BUDDY_HOME", home)
        .env("HOME", home)
        .output()
        .unwrap();
    assert!(on.status.success());
    // A big day in the middle of the week, whichever day it is by the time the view looks.
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let at = now.as_millis() as u64 - 4 * 24 * 60 * 60_000;
    let turn = |n| {
        json!({
            "v": 1, "id": format!("e{n}"), "device": "elsewhere", "device_label": "desk", "at": at,
            "host": "claude", "session": format!("s{n}"), "project": "p", "kind": "finished",
        })
    };
    let log: String = (0..100).map(|n| format!("{}\n", turn(n))).collect();
    fs::create_dir_all(home.join("events")).unwrap();
    fs::write(home.join("events/elsewhere.jsonl"), log).unwrap();
    // The orange of a starfish at noon, and as a quiet pane would soften the scenery.
    let starfish = ["2;236;112;40", "2;177;94;45"];
    for (size, is_shown) in [((80, 24), true), ((80, 23), false), ((80, 8), false)] {
        for args in [&[][..], &["--strip"]] {
            let seen = all_output(home, args, size);
            let is_there = starfish.iter().any(|color| seen.contains(color));
            assert_eq!(is_there, is_shown, "{args:?} {size:?}");
        }
    }
}

#[test]
fn the_beach_has_the_time_of_day_of_this_device_and_noon_without_a_zone() {
    let home = tempdir().unwrap();
    let home = home.path();
    // Where the color of the first pixel is that of the sky at the top.
    let (noon, night) = ("2;96;182;236", "2;20;27;66");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    // A zone in which it is between midnight and one o'clock now.
    let hour = now.as_secs() / 3600 % 24;
    let midnight = format!("XXX{hour}");
    for (time, zone, sky) in [
        (Some("12:00"), midnight.as_str(), noon),
        (Some("23:00"), "UTC0", night),
        (None, midnight.as_str(), night),
        (Some("late"), midnight.as_str(), night),
        (None, "Nowhere/At-all", noon),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
        command
            .arg("watch")
            .env("BUDDY_HOME", home)
            .env("HOME", home)
            .env("PATH", home.join("no-commands"))
            .env("TZ", zone)
            .env_remove("BUDDY_TIME");
        for name in ["TERM_PROGRAM", "REX_BLOCK", "TMUX_PANE", "CMUX_SURFACE_ID"] {
            command.env_remove(name);
        }
        if let Some(time) = time {
            command.env("BUDDY_TIME", time);
        }
        let (mut child, _tty, mut master) = spawn_sized(command, false, (80, 24));
        let output = read_in_background(master.try_clone().unwrap());
        assert!(wait_for(&output, sky.as_bytes()), "{time:?} {zone}");
        master.write_all(b"q").unwrap();
        assert!(wait(&mut child).success());
    }
}

#[test]
fn what_was_asked_for_comes_before_the_only_pet_and_the_species_before_none_or_several() {
    const PEBBLE: &[u8] = b"2;160;123;94";
    const SEVERAL: &str = "buddy watch: no pet of your own shown: there are several, choose one";
    let one = tempdir().unwrap();
    install(one.path(), "mine", "sheet.png", &block_sheet(200));
    // One that cannot be read does not count.
    install(one.path(), "a-broken-one", "sheet.png", b"no picture");
    let two = tempdir().unwrap();
    install(two.path(), "mine", "sheet.png", &block_sheet(200));
    install(two.path(), "other", "sheet.png", &block_sheet(100));
    let broken = tempdir().unwrap();
    install(broken.path(), "torn", "sheet.png", b"no picture");
    let empty = tempdir().unwrap();
    fs::create_dir(empty.path().join("pets")).unwrap();
    let none = tempdir().unwrap();

    let mine = code(color(0, 0, 200), true);
    let other = code(color(0, 0, 100), true);
    let torn = "buddy watch: pet torn not shown: its sprite sheet is damaged";
    for (home, args, drawn, said) in [
        (&one, &[][..], &mine[..], ""),
        (&one, &["--species", "pebble"], PEBBLE, ""),
        (&one, &["--pet", "mine", "--species", "pebble"], &mine, ""),
        (&one, &["--pet=nowhere"], SPROUT, "pet nowhere not shown"),
        (&one, &["--pet=../pets/mine"], SPROUT, "an ID has only"),
        (&two, &[], SPROUT, SEVERAL),
        (&two, &["--pet=other"], &other, ""),
        (&two, &["--species=pebble"], PEBBLE, ""),
        (&broken, &[], SPROUT, torn),
        (&broken, &["--pet=torn", "--species=pebble"], PEBBLE, torn),
        (&empty, &[], SPROUT, ""),
        (&none, &[], SPROUT, ""),
    ] {
        let seen = all_output(home.path(), args, (40, 10));
        for color in [SPROUT, PEBBLE, &mine, &other] {
            let has = seen.contains(std::str::from_utf8(color).unwrap());
            assert_eq!(has, color == drawn, "{args:?}: {color:?}");
        }
        // The reason comes once, after the view has left the screen.
        let (view, after) = seen.rsplit_once("\x1b[?1049l").unwrap();
        assert!(!view.contains("buddy watch:"), "{args:?}");
        let times = after.matches("buddy watch:").count();
        assert_eq!(times, usize::from(!said.is_empty()), "{args:?}: {after}");
        assert!(after.contains(said), "{args:?}: {after}");
    }
    assert_eq!(fs::read_dir(none.path()).unwrap().count(), 0);

    // In a pipe, stdout stays as it is and stderr has the reason.
    let output = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .arg("watch")
        .env("BUDDY_HOME", broken.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success());
    let sunshine = "Levey is enjoying the sunshine on the beach.\n";
    assert_eq!(String::from_utf8(output.stdout).unwrap(), sunshine);
    assert!(String::from_utf8(output.stderr).unwrap().starts_with(torn));

    // A strip without a terminal has nobody to tell either.
    let output = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .args(["watch", "--strip"])
        .env("BUDDY_HOME", broken.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), sunshine);
    assert!(output.stderr.is_empty());
}

#[test]
fn a_session_that_works_has_a_boat_until_it_finishes() {
    let hull = String::from_utf8(code([120, 72, 52], true)).unwrap();
    let home = tempdir().unwrap();
    let home = home.path();
    fs::create_dir_all(home.join("events")).unwrap();
    let log = |kind: &str| {
        let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let event = json!({
            "v": 1, "id": kind, "device": "elsewhere", "device_label": "desk", "at": at.as_millis() as u64,
            "host": "codex", "session": "s", "project": "p", "kind": kind,
        });
        fs::write(home.join("events/elsewhere.jsonl"), format!("{event}\n")).unwrap();
    };
    let shows_hull = |home: &Path| all_output(home, &[], (80, 8)).contains(&hull);
    log("working");
    assert!(shows_hull(home));
    log("finished");
    assert!(!shows_hull(home));
}

#[test]
fn a_strip_keeps_the_reason_to_itself() {
    let home = tempdir().unwrap();
    install(home.path(), "torn", "sheet.png", b"no picture");
    let seen = all_output(home.path(), &["--strip", "--pet=torn"], (80, 8));
    assert!(!seen.contains("buddy watch:"));
}

#[test]
fn text_fallback_accepts_a_closed_pipe() {
    let home = tempdir().unwrap();
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let status = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .arg("watch")
        .env("BUDDY_HOME", home.path())
        .stdin(Stdio::null())
        .stdout(writer)
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
}

/// Writes the log of another device with a waiting and a finished session.
fn leave_bottles(home: &Path) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let at = now.as_millis() - 125_000;
    let line = |id: &str, project: &str, kind: &str| {
        format!(
            "{{\"v\":1,\"id\":\"{id}\",\"device\":\"other\",\"device_label\":\"laptop\",\"at\":{at},\
             \"host\":\"claude\",\"session\":\"{id}\",\"project\":\"{project}\",\"kind\":\"{kind}\"}}\n"
        )
    };
    let events = home.join("events");
    fs::create_dir(&events).unwrap();
    let log = line("done", "web", "finished") + &line("ask", "buddy", "needs_you");
    fs::write(events.join("other.jsonl"), log).unwrap();
}

fn report(home: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .arg("watch")
        .env("BUDDY_HOME", home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", output.status);
    String::from_utf8(output.stdout).unwrap()
}

/// Starts `buddy watch` in a quiet pane. Returns it with both ends of its terminal.
fn watch_in_terminal(home: &Path) -> (Child, File, File) {
    // No jump may ever reach the terminal the tests run in.
    watch_with_path(home, &home.join("no-commands"))
}

/// The same, with the only directory in which it can find other programs.
fn watch_with_path(home: &Path, path: &Path) -> (Child, File, File) {
    spawn_watch(home, path, false)
}

/// The same, optionally with the terminal as its controlling terminal, as in a real pane.
fn spawn_watch(home: &Path, path: &Path, controlling: bool) -> (Child, File, File) {
    spawn_watch_with(home, path, &[], controlling)
}

fn spawn_watch_with(
    home: &Path,
    path: &Path,
    args: &[&str],
    controlling: bool,
) -> (Child, File, File) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
    command
        .arg("watch")
        .args(args)
        .env("BUDDY_HOME", home)
        .env("HOME", home)
        .env("PATH", path);
    spawn(command, controlling)
}

const OWN: &str = "00000000-0000-4000-8000-00000000000a";
const BLOCK: &str = "block:00000000-0000-7000-8000-000000000001";
const SESSION: &str = "session:00000000-0000-7000-8000-000000000002";
const SERVER: &str = "unix:///tmp/a%20b/rex.sock";
const TOLD: &str = "buddy — waiting for you · 2m ago";

/// A device with one waiting session, and stubs in place of the terminals' commands.
struct Desk {
    dir: TempDir,
}

impl Desk {
    /// `device` is where the session runs. The device under test is always `OWN`.
    fn new(device: &str, panes: &str) -> Self {
        let desk = Self {
            dir: tempdir().unwrap(),
        };
        for dir in ["home/events", "bin"] {
            fs::create_dir_all(desk.path(dir)).unwrap();
        }
        fs::write(desk.path("home/device-id"), OWN).unwrap();
        fs::write(desk.path("home/device-name"), "laptop").unwrap();
        fs::write(desk.path("home/panes.json"), panes).unwrap();
        desk.ask(device, "s1", "buddy", 125);
        desk
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn ask(&self, device: &str, session: &str, project: &str, seconds: u128) {
        let id = format!("{device}-{session}");
        self.note(device, &id, session, project, "needs_you", seconds);
    }

    fn note(&self, device: &str, id: &str, session: &str, project: &str, kind: &str, ago: u128) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let at = now.as_millis() - ago * 1000;
        // This device was called something else when it wrote its events, which nobody may see.
        let label = if device == OWN { "old-host" } else { "laptop" };
        let line = format!(
            "{{\"v\":1,\"id\":\"{id}\",\"device\":\"{device}\",\
             \"device_label\":\"{label}\",\"at\":{at},\"host\":\"claude\",\
             \"session\":\"{session}\",\"project\":\"{project}\",\"kind\":\"{kind}\"}}\n"
        );
        let log = self.path(&format!("home/events/{device}.jsonl"));
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .unwrap();
        log.write_all(line.as_bytes()).unwrap();
    }

    /// `buddy open`, able to find only the stubs.
    fn open(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
        command
            .arg("open")
            .args(args)
            .env("BUDDY_HOME", self.path("home"))
            .env("HOME", self.path("home"))
            .env("PATH", self.path("bin"))
            .stdin(Stdio::null());
        command
    }

    /// Runs it and returns its answer, which has to be one line.
    fn answer(&self, args: &[&str]) -> Value {
        let output = self.open(args).output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success(), "{args:?}: {}", output.status);
        assert!(output.stderr.is_empty(), "{args:?}");
        assert_eq!(text.lines().count(), 1, "{text}");
        serde_json::from_str(&text).unwrap()
    }

    /// Notes its arguments on one line, separated by `|`, then goes on with `body`.
    fn stub(&self, name: &str, body: &str) {
        let calls = self.path("calls");
        let script = format!(
            "#!/bin/sh\nline={name}\nfor arg; do line=\"$line|$arg\"; done\n\
             echo \"$line\" >>'{}'\necho GARBAGE >&2\n{body}\n",
            calls.display()
        );
        let path = self.path(&format!("bin/{name}"));
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        let calls = fs::read_to_string(self.path("calls")).unwrap_or_default();
        calls.lines().map(String::from).collect()
    }

    fn wait_for_calls(&self, count: usize) -> Vec<String> {
        let deadline = Instant::now() + LIMIT;
        while self.calls().len() < count && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        self.calls()
    }

    fn opened(&self) -> usize {
        let log = self.path(&format!("home/events/{OWN}.jsonl"));
        let log = fs::read_to_string(log).unwrap_or_default();
        log.matches(r#""kind":"opened""#).count()
    }

    fn watch(&self) -> View {
        let (child, tty, keys) = watch_with_path(&self.path("home"), &self.path("bin"));
        let output = read_in_background(keys.try_clone().unwrap());
        assert!(wait_for(&output, b"\x1b[?1049h"), "never drew the view");
        View {
            child,
            _tty: tty,
            keys,
            output,
        }
    }
}

struct View {
    child: Child,
    _tty: File,
    keys: File,
    output: Receiver<u8>,
}

impl View {
    fn press(&mut self, key: &[u8]) {
        self.keys.write_all(key).unwrap();
    }

    fn shows(&self, text: &str) -> bool {
        wait_for(&self.output, text.as_bytes())
    }

    /// Leaves and returns everything drawn since the last text that was waited for.
    fn quit(mut self) -> String {
        self.press(b"q");
        let status = wait(&mut self.child);
        assert!(status.success(), "{status}");
        thread::sleep(Duration::from_millis(50));
        String::from_utf8_lossy(&self.output.try_iter().collect::<Vec<u8>>()).into_owned()
    }
}

fn rex_pane(block: &str) -> String {
    format!(
        r#"[{{"host":"claude","session":"s1","terminal":"rex","block":"{block}","server":"{SERVER}"}}]"#
    )
}

fn tmux_pane(pane: &str) -> String {
    format!(
        r#"[{{"host":"claude","session":"s1","terminal":"tmux","pane":"{pane}","socket":"/tmp/t/default"}}]"#
    )
}

const SURFACE: &str = "00000000-0000-4000-8000-0000000000AB";

fn cmux_pane(surface: &str, socket: &str) -> String {
    format!(
        r#"[{{"host":"claude","session":"s1","terminal":"cmux","surface":"{surface}","socket":{socket}}}]"#
    )
}

const NOISE: &str = "echo GARBAGE";

/// Tells which session holds the block, as Rex does.
fn answer() -> String {
    format!("case \"$*\" in *inspect*) echo '{{\"session_id\":\"{SESSION}\"}}';; *) {NOISE};; esac")
}

#[test]
fn enter_goes_to_the_rex_pane_of_a_local_session() {
    let desk = Desk::new(OWN, &rex_pane(BLOCK));
    desk.stub("rex", &answer());
    let mut view = desk.watch();
    view.press(b"\r");
    assert!(view.shows(TOLD));
    let calls = desk.wait_for_calls(3);
    view.quit();
    let rex = format!("rex|-S|{SERVER}|--autostart=false");
    assert_eq!(
        calls,
        [
            format!("{rex}|focus|-s|{BLOCK}|{BLOCK}"),
            format!("{rex}|session|inspect|{BLOCK}|--json"),
            format!("{rex}|do|session.select|session_id={SESSION}"),
        ]
    );
    assert_eq!(desk.opened(), 1);
}

#[test]
fn enter_goes_to_the_tmux_pane_of_a_local_session() {
    let desk = Desk::new(OWN, &tmux_pane("%12"));
    desk.stub("tmux", NOISE);
    let mut view = desk.watch();
    view.press(b"\r");
    assert!(view.shows(TOLD));
    let calls = desk.wait_for_calls(1);
    view.quit();
    assert_eq!(calls, ["tmux|-S|/tmp/t/default|switch-client|-t|%12"]);
    assert_eq!(desk.opened(), 1);
}

#[test]
fn enter_goes_to_the_cmux_surface_of_a_local_session() {
    let focus = format!("focus-panel|--panel|{SURFACE}");
    for (socket, call) in [
        (
            r#""/tmp/a b/cmux.sock""#,
            format!("cmux|--socket|/tmp/a b/cmux.sock|{focus}"),
        ),
        // Then cmux looks for its socket itself.
        ("null", format!("cmux|{focus}")),
    ] {
        let desk = Desk::new(OWN, &cmux_pane(SURFACE, socket));
        desk.stub("cmux", NOISE);
        let mut view = desk.watch();
        view.press(b"\r");
        assert!(view.shows(TOLD));
        let calls = desk.wait_for_calls(1);
        view.quit();
        assert_eq!(calls, [call]);
        assert_eq!(desk.opened(), 1);
    }
}

#[test]
fn enter_only_shows_the_text_without_a_pane_of_this_device() {
    let other = "00000000-0000-4000-8000-00000000000b";
    for (device, panes) in [
        // The same host and session ID as a local session, but another device wrote it.
        (other, rex_pane(BLOCK)),
        (OWN, "[]".into()),
        (OWN, rex_pane("--help")),
        (OWN, tmux_pane("%1;kill-server")),
        (OWN, cmux_pane("surface:4", "null")),
        (OWN, cmux_pane("--help", "null")),
        (OWN, cmux_pane(SURFACE, r#""--password""#)),
    ] {
        let desk = Desk::new(device, &panes);
        desk.stub("cmux", NOISE);
        desk.stub("rex", &answer());
        desk.stub("tmux", NOISE);
        let mut view = desk.watch();
        view.press(b"\r");
        assert!(view.shows(TOLD), "{panes}");
        // Time enough for a jump that should not happen.
        thread::sleep(Duration::from_millis(300));
        view.quit();
        assert!(desk.calls().is_empty(), "{device} {panes}");
        assert_eq!(desk.opened(), 1);
    }
}

#[test]
fn a_missing_failing_or_slow_command_does_not_disturb_the_view() {
    for body in [
        None,
        Some("echo GARBAGE; exit 1"),
        Some("echo GARBAGE; exec /bin/sleep 10"),
    ] {
        let desk = Desk::new(OWN, &rex_pane(BLOCK));
        if let Some(body) = body {
            desk.stub("rex", body);
        }
        let mut view = desk.watch();
        view.press(b"\r");
        assert!(view.shows(TOLD), "{body:?}");
        let expected = usize::from(body.is_some());
        assert_eq!(desk.wait_for_calls(expected).len(), expected);
        // It still draws and answers to keys.
        let pressed = Instant::now();
        view.press(b"\r");
        assert!(view.shows("\x1b["), "{body:?}");
        let rest = view.quit();
        assert!(pressed.elapsed() < Duration::from_secs(3), "{body:?}");
        assert!(!rest.contains("GARBAGE"), "{body:?}");
        assert_eq!(desk.opened(), 1);
    }
}

#[test]
fn a_session_that_still_waits_can_be_reached_again() {
    let desk = Desk::new(OWN, &tmux_pane("%12"));
    desk.stub("tmux", NOISE);
    let mut view = desk.watch();
    let call = "tmux|-S|/tmp/t/default|switch-client|-t|%12";
    for times in 1..=2 {
        view.press(b"\r");
        assert_eq!(desk.wait_for_calls(times), vec![call; times]);
    }
    assert!(!view.quit().contains("nothing waiting"));
    assert_eq!(desk.opened(), 1);
}

#[test]
fn enter_moves_on_to_the_next_session_that_still_waits() {
    let one = tmux_pane("%12");
    let two = one.replace("s1", "s2").replace("%12", "%13");
    let both = format!("{},{}", one.trim_end_matches(']'), &two[1..]);
    let desk = Desk::new(OWN, &both);
    desk.ask(OWN, "s2", "buddy", 65);
    desk.stub("tmux", NOISE);
    let mut view = desk.watch();
    for times in 1..=4 {
        view.press(b"\r");
        assert_eq!(desk.wait_for_calls(times).len(), times);
    }
    view.quit();
    let panes: Vec<String> = desk
        .calls()
        .iter()
        .map(|c| c[c.len() - 3..].into())
        .collect();
    assert_eq!(panes, ["%12", "%13", "%12", "%13"]);
    assert_eq!(desk.opened(), 2);
}

#[test]
fn a_bottle_that_cannot_be_opened_does_not_move_the_focus() {
    let desk = Desk::new(OWN, &tmux_pane("%12"));
    desk.stub("tmux", NOISE);
    // The session is known from another file, and a directory blocks the log to write to.
    let log = desk.path(&format!("home/events/{OWN}.jsonl"));
    fs::rename(&log, desk.path("home/events/older.jsonl")).unwrap();
    fs::create_dir(&log).unwrap();
    let mut view = desk.watch();
    view.press(b"\r");
    assert!(view.shows("could not open the bottle"));
    // Time enough for a jump that should not happen.
    thread::sleep(Duration::from_millis(300));
    view.quit();
    assert!(desk.calls().is_empty());
}

#[test]
fn a_new_selection_without_a_pane_stops_the_jump_before_it() {
    for next in ["web — waiting for you · 1m ago", "nothing waiting"] {
        let desk = Desk::new(OWN, &rex_pane(BLOCK));
        if next == "nothing waiting" {
            let log = desk.path(&format!("home/events/{OWN}.jsonl"));
            let finished = fs::read_to_string(&log).unwrap();
            fs::write(&log, finished.replace("needs_you", "finished")).unwrap();
        } else {
            desk.ask("00000000-0000-4000-8000-00000000000b", "s2", "web", 65);
        }
        // The first command only ends once the test allows it.
        let gate = desk.path("bin/gate");
        let hold = format!(
            "while [ ! -e '{}' ]; do /bin/sleep 0.02; done",
            gate.display()
        );
        desk.stub("rex", &format!("{hold}\n{}", answer()));
        let mut view = desk.watch();
        view.press(b"\r");
        assert_eq!(desk.wait_for_calls(1).len(), 1, "{next}");
        // Any other key puts the text away.
        view.press(b"x\r");
        assert!(view.shows(next), "{next}");
        fs::write(gate, "").unwrap();
        // Time enough for the commands that should not follow.
        thread::sleep(Duration::from_millis(300));
        view.quit();
        assert_eq!(desk.calls().len(), 1, "{next}");
    }
}

#[test]
fn leaving_the_view_stops_a_command_that_hangs() {
    for (keys, signal) in [
        ("q", None),
        ("", Some(Signal::TERM)),
        ("", Some(Signal::HUP)),
        // The loop is stuck in the input library, as in `signals_restore_the_terminal`.
        ("\x1b[", Some(Signal::TERM)),
        // Neither: the terminal closes.
        ("", None),
    ] {
        let desk = Desk::new(OWN, &tmux_pane("%12"));
        let pid = desk.path("pid");
        // The number only counts once it is complete, so the file appears with it.
        let note = format!("echo $$ >'{0}.new'; /bin/mv '{0}.new' '{0}'", pid.display());
        desk.stub("tmux", &format!("{note}; exec /bin/sleep 10"));
        let mut view = desk.watch();
        view.press(b"\r");
        let deadline = Instant::now() + LIMIT;
        while !pid.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        let command: i32 = fs::read_to_string(pid).unwrap().trim().parse().unwrap();
        view.press(keys.as_bytes());
        if !keys.is_empty() && signal.is_some() {
            // Time enough to read it.
            thread::sleep(Duration::from_millis(300));
        }
        let left = Instant::now();
        let mut open = Some((view.keys, view.output));
        match signal {
            Some(signal) => kill_process(Pid::from_child(&view.child), signal).unwrap(),
            None if keys.is_empty() => open = None,
            None => {}
        }
        let status = wait(&mut view.child);
        drop(open);
        assert!(status.success(), "{keys:?} {signal:?}: {status}");
        let took = left.elapsed();
        assert!(took < Duration::from_secs(3), "{keys:?} {signal:?}");
        // The view has waited for the command, so nothing is left of it, not even a zombie.
        let gone = test_kill_process(Pid::from_raw(command).unwrap()).is_err();
        assert!(gone, "{keys:?} {signal:?}: still running");
    }
}

const ELSEWHERE: &str = "00000000-0000-4000-8000-00000000000b";
/// Sessions and events with IDs like real ones.
const HERE: &str = "00000000-0000-4000-8000-0000000000e1";
const NEXT: &str = "00000000-0000-4000-8000-0000000000e2";
const LAST: &str = "00000000-0000-4000-8000-0000000000e3";

#[test]
fn open_does_what_enter_does_and_says_so() {
    for (panes, terminal, calls) in [
        (rex_pane(BLOCK), "rex", 3),
        (tmux_pane("%12"), "tmux", 1),
        (cmux_pane(SURFACE, r#""/tmp/cmux.sock""#), "cmux", 1),
    ] {
        let desk = Desk::new(OWN, &panes);
        desk.stub("cmux", NOISE);
        desk.stub("rex", &answer());
        desk.stub("tmux", NOISE);
        desk.note(OWN, LAST, "s2", "web", "finished", 3600);
        // The one that waits comes first, although the other is older.
        let lines = json!([
            "claude · buddy · laptop — waiting for you · 2m ago",
            "buddy · laptop — waiting for you · 2m ago",
            "buddy — waiting for you · 2m ago",
            "buddy — waiting for you",
        ]);
        // Its ID is not a UUID, so it is not passed on.
        let expected = json!({
            "v": 1, "type": "opened", "lines": lines, "jump": "done", "terminal": terminal,
        });
        assert_eq!(desk.answer(&[]), expected);
        assert_eq!(desk.calls().len(), calls);
        assert_eq!(desk.opened(), 1);

        let second = desk.answer(&[]);
        assert_eq!(second["type"], "opened");
        assert_eq!(second["id"], LAST);
        assert_eq!(second["lines"][3], "web — finished");
        assert_eq!(second["jump"], "unknown");
        assert_eq!(second["terminal"], Value::Null);
        assert_eq!(desk.opened(), 2);

        // No bottle is left, but one still waits. That records nothing.
        let third = desk.answer(&[]);
        assert_eq!(third["type"], "waiting");
        assert_eq!(third["lines"], lines);
        assert_eq!(third["jump"], "done");
        assert_eq!(desk.calls().len(), 2 * calls);
        assert_eq!(desk.opened(), 2);
    }
}

#[test]
fn events_of_this_device_show_its_current_name_and_others_the_one_they_carry() {
    let desk = Desk::new(OWN, "[]");
    desk.note(ELSEWHERE, NEXT, "s2", "web", "finished", 60);
    let name = |name: &str| fs::write(desk.path("home/device-name"), name).unwrap();
    name("desk");
    let theirs = "claude · web · laptop — finished · 1m ago";
    assert_eq!(
        report(&desk.path("home")),
        format!("claude · buddy · desk — waiting for you · 2m ago\n{theirs}\n")
    );
    let ours = |name: &str| format!("buddy · {name} — waiting for you · 2m ago");

    // The view is open while the name changes.
    let mut view = desk.watch();
    name("m1");
    view.press(b"\r");
    // Short enough for the version with the name to fit into the 40 columns of the pane.
    assert!(view.shows(&ours("m1")));
    view.quit();
    name("m2");
    // One after the other: the other device's bottle, then the session that still waits here.
    let answer = desk.answer(&[]);
    assert_eq!(answer["type"], "opened");
    assert_eq!(answer["lines"][0], theirs);
    assert_eq!(desk.answer(&[])["lines"][1], ours("m2"));

    // The log keeps what was written.
    let log = fs::read_to_string(desk.path(&format!("home/events/{OWN}.jsonl"))).unwrap();
    assert!(log.lines().next().unwrap().contains("old-host"));
}

#[test]
fn an_opened_event_carries_the_name_of_this_device() {
    for (name, label) in [(None, "device-0000"), (Some("desk"), "desk")] {
        let desk = Desk::new("other", "[]");
        let file = desk.path("home/device-name");
        match name {
            Some(name) => fs::write(file, name).unwrap(),
            None => fs::remove_file(file).unwrap(),
        }
        assert_eq!(desk.answer(&[])["type"], "opened");
        let log = fs::read_to_string(desk.path(&format!("home/events/{OWN}.jsonl"))).unwrap();
        let event: Value = serde_json::from_str(&log).unwrap();
        assert_eq!(event["kind"], "opened");
        assert_eq!(event["device_label"], label);
    }
}

#[test]
fn open_says_the_jump_failed_when_rex_names_no_session_to_select() {
    let desk = Desk::new(OWN, &rex_pane(BLOCK));
    desk.stub(
        "rex",
        "case \"$*\" in *inspect*) echo '{\"session_id\":\"--help\"}';; esac",
    );
    let answer = desk.answer(&[]);
    assert_eq!(answer["type"], "opened");
    assert_eq!(answer["jump"], "failed");
    // The focus within the session and the question, but nothing made from the answer.
    assert_eq!(desk.calls().len(), 2);
}

#[test]
fn open_finds_rex_where_it_keeps_its_command() {
    let desk = Desk::new(OWN, &rex_pane(BLOCK));
    desk.stub("rex", &answer());
    move_rex_home(&desk.path("bin/rex"), &desk.path("home"));
    let found = desk.answer(&[]);
    assert_eq!(found["jump"], "done");
    assert_eq!(found["terminal"], "rex");
    assert_eq!(desk.calls().len(), 3);

    // Without it, only the file that cannot be started is left, then nothing. The session still waits.
    fs::remove_file(desk.path("home").join(REX_IN_HOME)).unwrap();
    for _ in 0..2 {
        let missing = desk.answer(&[]);
        assert_eq!(missing["jump"], "failed");
        assert_eq!(missing["terminal"], "rex");
        let _ = fs::remove_file(desk.path("bin/rex"));
    }
    assert_eq!(desk.calls().len(), 3);
}

#[test]
fn open_only_tells_the_text_without_a_pane_of_this_device() {
    for (device, panes, jump) in [
        (ELSEWHERE, rex_pane(BLOCK), "elsewhere"),
        (OWN, "[]".into(), "unknown"),
        (OWN, rex_pane("--help"), "unknown"),
        (OWN, tmux_pane("%1;kill-server"), "unknown"),
        (OWN, cmux_pane("surface:4", "null"), "unknown"),
        (OWN, cmux_pane(SURFACE, r#""127.0.0.1:4000""#), "unknown"),
    ] {
        let desk = Desk::new(device, &panes);
        desk.stub("cmux", NOISE);
        desk.stub("rex", &answer());
        desk.stub("tmux", NOISE);
        let answer = desk.answer(&[]);
        assert_eq!(answer["type"], "opened", "{panes}");
        assert_eq!(answer["jump"], jump, "{panes}");
        assert!(desk.calls().is_empty(), "{panes}");
        assert_eq!(desk.opened(), 1);
    }
}

#[test]
fn open_stays_when_the_bottle_is_from_the_session_it_was_called_from() {
    for (device, jump) in [
        (OWN, "here"),
        // Another device's log may name any session.
        (ELSEWHERE, "elsewhere"),
    ] {
        let desk = Desk::new(OWN, &tmux_pane("%12").replace("s1", HERE));
        desk.stub("tmux", NOISE);
        fs::remove_file(desk.path(&format!("home/events/{OWN}.jsonl"))).unwrap();
        desk.note(device, NEXT, HERE, "web", "needs_you", 5);
        let answer = desk.answer(&["--from", HERE]);
        assert_eq!(answer["type"], "opened");
        assert_eq!(answer["jump"], jump);
        assert!(desk.calls().is_empty());
        assert_eq!(desk.opened(), 1);
    }
}

#[test]
fn open_leaves_out_the_finished_bottle_of_the_session_it_was_called_from() {
    let desk = Desk::new(OWN, "[]");
    fs::remove_file(desk.path(&format!("home/events/{OWN}.jsonl"))).unwrap();
    // The user has just read the latest one.
    desk.note(OWN, HERE, HERE, "here", "finished", 5);
    desk.note(OWN, NEXT, "s2", "web", "finished", 60);
    let from = ["--from", HERE];
    assert_eq!(desk.answer(&from)["id"], NEXT);
    assert_eq!(desk.answer(&from)["type"], "nothing");
    // The bottle of a copy on another device is news.
    desk.note(ELSEWHERE, LAST, HERE, "copy", "finished", 90);
    assert_eq!(desk.answer(&from)["id"], LAST);
    // For everyone else, it is one like any other.
    assert_eq!(desk.answer(&[])["id"], HERE);
}

/// Two devices with waiting and finished sessions. Files are read by name, and `one` can be either.
fn mixed(one: &str, other: &str) -> Desk {
    let desk = Desk::new(OWN, "[]");
    fs::remove_file(desk.path(&format!("home/events/{OWN}.jsonl"))).unwrap();
    for (device, project, kind, minutes) in [
        (one, "f-old", "finished", 600),
        (one, "f-new", "finished", 1),
        (one, "w-short", "needs_you", 2),
        (other, "f-mid", "finished", 30),
        (other, "w-long", "needs_you", 20),
        (other, "f-next", "finished", 3),
    ] {
        desk.note(device, project, project, project, kind, minutes * 60 + 5);
    }
    desk
}

const MIXED: [&str; 6] = ["w-long", "w-short", "f-new", "f-next", "f-mid", "f-old"];

#[test]
fn every_way_to_open_takes_the_longest_wait_and_then_the_latest_finish() {
    for (one, other) in [(OWN, ELSEWHERE), (ELSEWHERE, OWN)] {
        let desk = mixed(one, other);
        let listed = report(&desk.path("home"));
        let projects = listed.lines().map(|line| line.split(" · ").nth(1).unwrap());
        assert_eq!(projects.collect::<Vec<_>>(), MIXED);
        // The two that wait, then the two latest that finished, and so on.
        for project in MIXED {
            let answer = desk.answer(&[]);
            assert_eq!(answer["type"], "opened", "{project}");
            let line = answer["lines"][3].as_str().unwrap();
            assert!(line.starts_with(&format!("{project} —")), "{line}");
        }
        // Then the longest wait again.
        let answer = desk.answer(&[]);
        assert_eq!(answer["type"], "waiting");
        assert!(answer["lines"][3].as_str().unwrap().starts_with("w-long"));

        let desk = mixed(one, other);
        let mut view = desk.watch();
        for count in 1..=MIXED.len() {
            view.press(b"\r");
            let deadline = Instant::now() + LIMIT;
            while desk.opened() < count && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
        }
        view.quit();
        let log = fs::read_to_string(desk.path(&format!("home/events/{OWN}.jsonl"))).unwrap();
        let events = log
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap());
        // The IDs are the names of the projects.
        let opened: Vec<Value> = events
            .filter(|event| event["kind"] == "opened")
            .map(|event| event["bottle"].clone())
            .collect();
        assert_eq!(opened, MIXED);
    }
}

#[test]
fn open_goes_to_the_codex_session_even_if_it_has_the_id_of_the_calling_one() {
    let pane = tmux_pane("%12").replace("s1", HERE);
    for (panes, jump, calls) in [
        (pane.replace("claude", "codex"), "done", 1),
        // This pane belongs to the Claude Code session with the same ID.
        (pane, "unknown", 0),
    ] {
        let desk = Desk::new(OWN, &panes);
        desk.stub("tmux", NOISE);
        let log = desk.path(&format!("home/events/{OWN}.jsonl"));
        fs::remove_file(&log).unwrap();
        desk.note(OWN, NEXT, HERE, "web", "needs_you", 5);
        let line = fs::read_to_string(&log).unwrap();
        fs::write(&log, line.replace("claude", "codex")).unwrap();
        let answer = desk.answer(&["--from", HERE]);
        let text = "codex · web · laptop — waiting for you · just now";
        assert_eq!(answer["lines"][0], text);
        assert_eq!(answer["jump"], jump);
        assert_eq!(desk.calls().len(), calls);
    }
}

#[test]
fn open_moves_on_through_the_sessions_that_still_wait() {
    let desk = Desk::new(OWN, "[]");
    fs::remove_file(desk.path(&format!("home/events/{OWN}.jsonl"))).unwrap();
    for (id, session, project, ago) in [
        (HERE, HERE, "first", 300),
        (NEXT, NEXT, "second", 200),
        (LAST, LAST, "third", 100),
    ] {
        desk.note(OWN, id, session, project, "needs_you", ago);
    }
    let shown = |args: &[&str]| {
        let answer = desk.answer(args);
        let kind = answer["type"].as_str().unwrap().to_string();
        (kind, answer["id"].as_str().unwrap().to_string())
    };
    for id in [HERE, NEXT, LAST] {
        // An open bottle comes first, whatever was shown before.
        assert_eq!(shown(&["--after", HERE]), ("opened".into(), id.into()));
    }
    for (args, id) in [
        (&[][..], HERE),
        (&["--after", HERE], NEXT),
        (&["--after", NEXT], LAST),
        (&["--after", LAST], HERE),
        // Not known here, so it starts again.
        (&["--after", OWN], HERE),
        // The user sits in front of the first one.
        (&["--from", HERE], NEXT),
        (&["--from", HERE, "--after", NEXT], LAST),
        // What was shown last waits no longer, so only where the user sits counts.
        (&["--from", HERE, "--after", OWN], NEXT),
    ] {
        assert_eq!(shown(args), ("waiting".into(), id.into()), "{args:?}");
    }
    assert_eq!(desk.opened(), 3);
}

#[test]
fn open_with_nothing_to_open_leaves_no_trace() {
    let home = tempdir().unwrap();
    let desk = Desk { dir: home };
    let calm = json!({ "v": 1, "type": "nothing", "working": 0 });
    assert_eq!(desk.answer(&["--from", HERE]), calm);
    assert_eq!(fs::read_dir(desk.dir.path()).unwrap().count(), 0);

    fs::create_dir_all(desk.path("home/events")).unwrap();
    desk.note(ELSEWHERE, NEXT, "s", "web", "working", 5);
    assert_eq!(desk.answer(&[])["working"], 1);
    assert_eq!(fs::read_dir(desk.path("home")).unwrap().count(), 1);
}

#[test]
fn open_takes_nothing_but_ids() {
    let desk = Desk::new(OWN, "[]");
    for option in ["--from", "--after"] {
        for id in ["", "s1", "../../etc", "$(reboot)", &format!("{HERE}0")] {
            let output = desk.open(&[&format!("{option}={id}")]).output().unwrap();
            assert_eq!(output.status.code(), Some(2), "{option} {id}");
            assert!(output.stdout.is_empty());
        }
    }
    assert_eq!(desk.opened(), 0);
}

#[test]
fn open_that_cannot_write_fails_without_a_jump() {
    let desk = Desk::new(OWN, &tmux_pane("%12"));
    desk.stub("tmux", NOISE);
    let log = desk.path(&format!("home/events/{OWN}.jsonl"));
    fs::rename(&log, desk.path("home/events/older.jsonl")).unwrap();
    fs::create_dir(&log).unwrap();
    let output = desk.open(&[]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("buddy open: "));
    assert!(desk.calls().is_empty());
}

#[test]
fn open_ends_by_itself_when_the_terminal_fails_or_hangs() {
    let (fails, hangs) = ("echo GARBAGE; exit 1", "exec /bin/sleep 30");
    let cmux = cmux_pane(SURFACE, "null");
    // Never without a stub for cmux, because the one inside a real app would run.
    for (terminal, panes, body) in [
        ("rex", rex_pane(BLOCK), None),
        ("rex", rex_pane(BLOCK), Some(fails)),
        ("rex", rex_pane(BLOCK), Some(hangs)),
        ("cmux", cmux.clone(), Some(fails)),
        ("cmux", cmux, Some(hangs)),
    ] {
        let desk = Desk::new(OWN, &panes);
        if let Some(body) = body {
            desk.stub(terminal, body);
        }
        let start = Instant::now();
        let answer = desk.answer(&[]);
        assert_eq!(answer["type"], "opened", "{terminal} {body:?}");
        assert_eq!(answer["jump"], "failed", "{terminal} {body:?}");
        assert_eq!(answer["terminal"], terminal, "{body:?}");
        let took = start.elapsed();
        assert!(took < Duration::from_secs(8), "{terminal} {body:?}");
        assert_eq!(desk.calls().len(), usize::from(body.is_some()));
        assert_eq!(desk.opened(), 1);
    }
}

#[test]
fn stopping_open_stops_a_command_that_hangs() {
    for signal in [Signal::TERM, Signal::INT, Signal::HUP] {
        let desk = Desk::new(OWN, &tmux_pane("%12"));
        let pid = desk.path("pid");
        let note = format!("echo $$ >'{0}.new'; /bin/mv '{0}.new' '{0}'", pid.display());
        desk.stub("tmux", &format!("{note}; exec /bin/sleep 30"));
        let mut child = desk.open(&[]).stdout(Stdio::null()).spawn().unwrap();
        let deadline = Instant::now() + LIMIT;
        while !pid.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let command: i32 = fs::read_to_string(pid).unwrap().trim().parse().unwrap();
        let asked = Instant::now();
        kill_process(Pid::from_child(&child), signal).unwrap();
        wait(&mut child);
        assert!(asked.elapsed() < Duration::from_secs(2), "{signal:?}");
        let gone = test_kill_process(Pid::from_raw(command).unwrap()).is_err();
        assert!(gone, "{signal:?}: still running");
    }
}

#[test]
fn opening_from_several_sessions_at_once_loses_nothing() {
    let desk = Desk::new(OWN, "[]");
    let children: Vec<Child> = (0..8)
        .map(|_| desk.open(&[]).stdout(Stdio::piped()).spawn().unwrap())
        .collect();
    for child in children {
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
        // Whoever comes too late to open it still gets the same session.
        assert_eq!(answer["lines"][3], "buddy — waiting for you");
    }
    let log = fs::read_to_string(desk.path(&format!("home/events/{OWN}.jsonl"))).unwrap();
    let kinds: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["kind"].clone())
        .collect();
    assert_eq!(kinds[0], "needs_you");
    assert!(kinds.len() > 1 && kinds[1..].iter().all(|kind| kind == "opened"));
    assert_eq!(
        report(&desk.path("home")),
        "Levey is enjoying the sunshine on the beach.\n"
    );
}

#[test]
fn a_sync_that_starts_by_itself_has_no_terminal() {
    let desk = Desk::new(OWN, &tmux_pane("%12"));
    // Both are started by the same view. Only what syncs must be unable to ask the user something.
    for name in ["tmux", "git"] {
        let seen = desk.path(name);
        let look = "if (: </dev/tty) 2>/dev/null; then echo terminal; else echo none; fi";
        desk.stub(name, &format!("{look} >>'{}'", seen.display()));
    }
    let setup = r#"{"transport":"git","url":"/nowhere/remote.git"}"#;
    fs::write(desk.path("home/sync.json"), setup).unwrap();
    let (home, bin) = (desk.path("home"), desk.path("bin"));
    let (mut child, _tty, mut keys) = spawn_watch(&home, &bin, true);
    let output = read_in_background(keys.try_clone().unwrap());
    assert!(wait_for(&output, b"\x1b[?1049h"), "never drew the view");
    keys.write_all(b"\r").unwrap();
    assert!(wait_for(&output, TOLD.as_bytes()));
    let seen = |name: &str| fs::read_to_string(desk.path(name)).unwrap_or_default();
    let deadline = Instant::now() + LIMIT;
    while (seen("tmux").is_empty() || !desk.calls().iter().any(|call| call.contains("|push|")))
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(20));
    }
    keys.write_all(b"q").unwrap();
    assert!(wait(&mut child).success());
    // Ends what still waits.
    fs::remove_file(desk.path("home/sync.json")).unwrap();
    let lock = File::open(desk.path("home/sync-background.lock")).unwrap();
    while lock.try_lock().is_err() && Instant::now() < deadline + LIMIT {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(seen("tmux"), "terminal\n");
    let git = seen("git");
    assert!(git.contains("none") && !git.contains("terminal"), "{git}");
}
