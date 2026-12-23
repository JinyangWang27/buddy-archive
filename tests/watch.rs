//! Runs the real binary to check how `buddy watch` leaves the terminal and pipes.
#![cfg(unix)]

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{LocalModes, Winsize, tcgetattr, tcsetwinsize};

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn signals_restore_the_terminal() {
    for signal in [Signal::TERM, Signal::HUP] {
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
        let output = read_in_background(File::from(master));

        let mut child = Command::new(env!("CARGO_BIN_EXE_buddy"))
            .arg("watch")
            .stdin(tty.try_clone().unwrap())
            .stdout(tty.try_clone().unwrap())
            .spawn()
            .unwrap();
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
fn text_fallback_accepts_a_closed_pipe() {
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    let status = Command::new(env!("CARGO_BIN_EXE_buddy"))
        .arg("watch")
        .stdin(Stdio::null())
        .stdout(writer)
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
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
