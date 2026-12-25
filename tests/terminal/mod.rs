//! A terminal for the real binary, small like a quiet pane. Shared by the tests that need one.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rustix::io::{FdFlags, fcntl_setfd};
use rustix::process::{ioctl_tiocsctty, setsid};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};

pub const LIMIT: Duration = Duration::from_secs(5);

/// Starts a command in a terminal, optionally as its controlling terminal, as in a real pane. Returns
/// it with both ends of the terminal.
pub fn spawn(command: Command, controlling: bool) -> (Child, File, File) {
    spawn_sized(command, controlling, (40, 10))
}

/// The same with this many columns and rows.
pub fn spawn_sized(
    mut command: Command,
    controlling: bool,
    (columns, rows): (u16, u16),
) -> (Child, File, File) {
    // A terminal only closes once no process holds a copy of its master, so none may inherit it,
    // not even one that another test starts right now.
    static SPAWNING: Mutex<()> = Mutex::new(());
    let _alone = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    fcntl_setfd(&master, FdFlags::CLOEXEC).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let name = ptsname(&master, Vec::new()).unwrap();
    let tty = OpenOptions::new()
        .read(true)
        .write(true)
        .open(std::ffi::OsStr::from_bytes(name.to_bytes()))
        .unwrap();
    let size = Winsize {
        ws_row: rows,
        ws_col: columns,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    tcsetwinsize(&tty, size).unwrap();
    if controlling {
        // SAFETY: both are plain system calls, which are allowed between fork and exec.
        unsafe {
            command.pre_exec(|| {
                setsid()?;
                ioctl_tiocsctty(io::stdin())?;
                Ok(())
            });
        }
    }
    let child = command
        .stdin(tty.try_clone().unwrap())
        .stdout(tty.try_clone().unwrap())
        .stderr(tty.try_clone().unwrap())
        .spawn()
        .unwrap();
    (child, tty, File::from(master))
}

pub fn read_in_background(mut master: File) -> Receiver<u8> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut chunk = [0; 4096];
        while let Ok(n @ 1..) = master.read(&mut chunk) {
            for &byte in &chunk[..n] {
                if sender.send(byte).is_err() {
                    // Closing between two frames finds the view waiting for keys.
                    thread::sleep(Duration::from_millis(50));
                    return;
                }
            }
        }
    });
    receiver
}

pub fn wait_for(output: &Receiver<u8>, wanted: &[u8]) -> bool {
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

pub fn wait(child: &mut Child) -> ExitStatus {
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
