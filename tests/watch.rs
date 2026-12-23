//! Runs the real binary to check `buddy watch` in a terminal and in pipes.
#![cfg(unix)]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{LocalModes, Winsize, tcgetattr, tcsetwinsize};
use tempfile::tempdir;

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn signals_restore_the_terminal() {
    for signal in [Signal::TERM, Signal::HUP] {
        let home = tempdir().unwrap();
        let (mut child, tty, master) = watch_in_terminal(home.path());
        let output = read_in_background(master);
        let entered = wait_for(&output, b"\x1b[?1049h");
        kill_process(Pid::from_child(&child), signal).unwrap();
        let status = wait(&mut child);

        assert!(entered, "{signal:?}: never drew the full-screen view");
        assert!(status.success(), "{signal:?}: {status}");
        assert!(
            wait_for(&output, b"\x1b[?1049l"),
            "{signal:?}: stayed in the full-screen view"
        );
        let modes = tcgetattr(&tty).unwrap().local_modes;
        assert!(
            modes.contains(LocalModes::ICANON | LocalModes::ECHO),
            "{signal:?}: stayed in raw mode"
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
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let name = ptsname(&master, Vec::new()).unwrap();
    let tty = OpenOptions::new()
        .read(true)
        .write(true)
        .open(std::ffi::OsStr::from_bytes(name.to_bytes()))
        .unwrap();
    let size = Winsize {
        ws_row: 10,
        ws_col: 40,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    tcsetwinsize(&tty, size).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .arg("watch")
        .env("BUDDY_HOME", home)
        .stdin(tty.try_clone().unwrap())
        .stdout(tty.try_clone().unwrap())
        .spawn()
        .unwrap();
    (child, tty, File::from(master))
}

fn read_in_background(mut master: File) -> Receiver<u8> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut chunk = [0; 4096];
        while let Ok(n @ 1..) = master.read(&mut chunk) {
            for &byte in &chunk[..n] {
                if sender.send(byte).is_err() {
                    return;
                }
            }
        }
    });
    receiver
}

fn wait_for(output: &Receiver<u8>, wanted: &[u8]) -> bool {
    let deadline = Instant::now() + LIMIT;
    let mut seen = Vec::new();
    while let Ok(byte) = output.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        seen.push(byte);
        if seen.ends_with(wanted) {
            return true;
        }
    }
    false
}

fn wait(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + LIMIT;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap()
}
