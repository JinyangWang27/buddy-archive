//! Finds the pane of a Codex session among real processes, through `ps` and `/proc`. On macOS,
//! `tests/codex_pane.rs` does this with stand-ins.
#![cfg(target_os = "linux")]

mod terminal;

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use terminal::{read_in_background, spawn, wait, wait_for};

const SESSION: &str = "00000000-0000-7000-8000-0000000000c1";
const SERVER: &str = "unix:///tmp/rex/server.sock";

fn block(number: u32) -> String {
    format!("block:00000000-0000-7000-8000-{number:012}")
}

/// A shell called `codex` that waits in a terminal of its own.
struct Codex {
    child: Child,
    _terminal: (File, File),
}

impl Drop for Codex {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = wait(&mut self.child);
    }
}

struct Device {
    dir: TempDir,
}

impl Device {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        for name in ["bin", "home", "here", "it's else where"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        let device = Self { dir };
        // Written by another process, or Linux may refuse to start it while a test runs beside this one.
        let copy = Command::new("cp")
            .args(["-L", "/bin/sh"])
            .arg(device.codex())
            .status();
        assert!(copy.unwrap().success());
        // What the shell runs when its first argument is that of the server.
        fs::write(device.path("here/app-server"), "echo ready\nread line\n").unwrap();
        device
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn codex(&self) -> PathBuf {
        self.path("bin/codex")
    }

    fn start(&self, number: u32, folder: &str, arguments: &[&str]) -> Codex {
        let mut command = Command::new(self.codex());
        command
            .args(arguments)
            .current_dir(self.path(folder))
            .env_clear()
            .env("HOME", self.path("home"))
            .env("PS1", "ready")
            .env("KEY", "a value REX_BLOCK=none")
            .env("TERM_PROGRAM", "rex")
            .env("REX_BLOCK", block(number))
            .env("REX_SERVER", SERVER);
        let (child, tty, master) = spawn(command, true);
        let output = read_in_background(master.try_clone().unwrap());
        let _terminal = (tty, master);
        let codex = Codex { child, _terminal };
        assert!(wait_for(&output, b"ready"), "{arguments:?}");
        codex
    }

    /// Runs the hook as the shared server does: the server has no terminal, and gives the hook a session of
    /// its own. Returns the record of panes.
    fn stop(&self) -> Value {
        let mut child = Command::new("setsid")
            .args(["--wait", "sh", "-c", r#"setsid "$0" hook codex; exit $?"#])
            .arg(env!("CARGO_BIN_EXE_buddy"))
            // Those of the terminal that happened to start the server.
            .env("TERM_PROGRAM", "rex")
            .env("REX_BLOCK", block(9))
            .env("REX_SERVER", SERVER)
            .env("BUDDY_HOME", self.path("data"))
            .env("HOME", self.path("home"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input =
            json!({"session_id": SESSION, "cwd": self.path("here"), "hook_event_name": "Stop"});
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.to_string().as_bytes()).unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
        read(&self.path("data/panes.json"))
    }
}

fn read(path: &Path) -> Value {
    fs::read(path).map_or(json!([]), |text| serde_json::from_slice(&text).unwrap())
}

#[test]
fn the_only_codex_in_the_folder_gives_its_pane() {
    let device = Device::new();
    assert_eq!(device.stop(), json!([]));
    let _elsewhere = device.start(1, "it's else where", &[]);
    assert_eq!(device.stop(), json!([]));
    let _server = device.start(2, "here", &["app-server"]);
    assert_eq!(device.stop(), json!([]));

    let here = device.start(3, "here", &[]);
    let found = json!([{
        "host": "codex", "session": SESSION,
        "terminal": "rex", "block": block(3), "server": SERVER, "inferred": true,
    }]);
    assert_eq!(device.stop(), found);

    // Two could be meant.
    let another = device.start(4, "here", &[]);
    assert_eq!(device.stop(), json!([]));
    drop(another);
    assert_eq!(device.stop(), found);
    drop(here);
    assert_eq!(device.stop(), json!([]));
}
