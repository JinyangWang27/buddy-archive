//! The terminal pane a session lives in, and how to bring it to the front.
//!
//! A pane is only ever read from this device's own environment or its own record, never from an event.

use std::env;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::cmux::Cmux;
use crate::rex::Rex;
use crate::store::is_id;

/// How long a terminal's commands may take together before they are given up.
pub const PATIENCE: Duration = Duration::from_secs(5);
/// How long looking at the processes may take. Some hooks have a second in total.
#[cfg(unix)]
const GLANCE: Duration = Duration::from_millis(500);
/// Longest server address or socket path worth keeping.
const LONGEST: usize = 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "terminal", rename_all = "snake_case")]
pub enum Pane {
    Rex {
        block: String,
        server: Option<String>,
    },
    Tmux {
        pane: String,
        socket: String,
    },
    Cmux {
        surface: String,
        socket: Option<String>,
    },
}

impl Pane {
    /// The pane this process runs in, if its terminal is known.
    pub fn from_env() -> Option<Self> {
        Self::from_vars(|name| env::var(name).ok().filter(|value| !value.is_empty()))
    }

    /// The same for a host that may run hooks in a background server. The server keeps the variables of
    /// the terminal that happened to start it, so they only count if the host itself has a terminal.
    pub fn from_env_of_terminal_host() -> Option<Self> {
        Self::from_env().filter(|_| host_has_terminal())
    }

    fn from_vars(var: impl Fn(&str) -> Option<String>) -> Option<Self> {
        // tmux comes first. It usually runs inside another terminal, whose variables it passes on.
        let pane = if let Some(pane) = var("TMUX_PANE") {
            // The socket path is followed by two more fields and may contain commas itself.
            let socket = var("TMUX")?.rsplitn(3, ',').last()?.to_string();
            Self::Tmux { pane, socket }
        } else if var("REX_BLOCK").is_some() {
            // A Rex server keeps the variables of the terminal it was started from, also those of cmux.
            return Self::rex_from_vars(var);
        } else {
            Self::Cmux {
                surface: var("CMUX_SURFACE_ID")?,
                socket: var("CMUX_SOCKET_PATH"),
            }
        };
        pane.is_valid().then_some(pane)
    }

    /// The Rex block a process belongs to that Buddy started itself, where tmux cannot be in between.
    pub fn rex_from_env() -> Option<Self> {
        Self::rex_from_vars(|name| env::var(name).ok().filter(|value| !value.is_empty()))
    }

    fn rex_from_vars(var: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let pane = Self::Rex {
            block: var("REX_BLOCK")?,
            server: var("REX_SERVER"),
        };
        pane.is_valid().then_some(pane)
    }

    /// Whether every part has the expected shape. None of them can then pass for an option.
    pub fn is_valid(&self) -> bool {
        let plain = |text: &str| text.len() <= LONGEST && !text.contains(char::is_control);
        match self {
            Self::Rex { block, server } => {
                has_id(block, "block:")
                    && server.as_deref().is_none_or(|server| {
                        plain(server)
                            && server.split_once("://").is_some_and(|(scheme, _)| {
                                !scheme.is_empty()
                                    && scheme.bytes().all(|b| b.is_ascii_alphanumeric())
                            })
                    })
            }
            Self::Tmux { pane, socket } => {
                let number = pane.strip_prefix('%').unwrap_or_default();
                (1..=10).contains(&number.len())
                    && number.bytes().all(|b| b.is_ascii_digit())
                    && plain(socket)
                    && Path::new(socket).is_absolute()
            }
            // Over `cmux ssh` the socket is a network address. That surface is on another machine.
            Self::Cmux { surface, socket } => {
                is_id(surface)
                    && socket
                        .as_deref()
                        .is_none_or(|socket| plain(socket) && Path::new(socket).is_absolute())
            }
        }
    }

    pub fn terminal(&self) -> &'static str {
        match self {
            Self::Rex { .. } => "rex",
            Self::Tmux { .. } => "tmux",
            Self::Cmux { .. } => "cmux",
        }
    }

    /// Runs the terminal's own commands for a few seconds at most. `None` means that one of them failed
    /// and the pane may not be in front.
    pub fn focus(&self, cancelled: &AtomicBool) -> Option<()> {
        match self {
            Self::Rex { .. } => Rex::of(self, cancelled)?.focus()?,
            Self::Cmux { .. } => Cmux::of(self, cancelled)?.focus()?,
            Self::Tmux { pane, socket } => {
                let mut command = Command::new("tmux");
                // Given a pane, this changes session, window and pane.
                command.args(["-S", socket, "switch-client", "-t", pane]);
                run(command, Instant::now() + PATIENCE, cancelled)?;
            }
        }
        Some(())
    }
}

/// Whether the process that started this hook is attached to a terminal. The hook itself never is,
/// because the host gives it a session of its own.
#[cfg(unix)]
fn host_has_terminal() -> bool {
    let mut command = Command::new("ps");
    command.args(["-A", "-o", "pid=", "-o", "ppid=", "-o", "tty="]);
    let deadline = Instant::now() + GLANCE;
    let leader = rustix::process::getpgrp().as_raw_nonzero().get();
    run(command, deadline, &AtomicBool::new(false))
        .is_some_and(|table| parent_has_terminal(&String::from_utf8_lossy(&table), leader))
}

#[cfg(not(unix))]
fn host_has_terminal() -> bool {
    false
}

/// Looks up the parent of `leader` in lines of process ID, parent ID and terminal. Only the parent
/// counts. A server without a terminal may itself have been started by a program that has one.
#[cfg(unix)]
fn parent_has_terminal(table: &str, leader: i32) -> bool {
    let find = |wanted: i32| {
        table.lines().find_map(|line| {
            let mut fields = line.split_whitespace();
            let pid: i32 = fields.next()?.parse().ok()?;
            let parent: i32 = fields.next()?.parse().ok()?;
            (pid == wanted).then(|| (parent, fields.next().unwrap_or_default()))
        })
    };
    // Without a terminal, the column holds `?`, `??` or `-`.
    find(leader)
        .and_then(|(parent, _)| find(parent))
        .is_some_and(|(_, terminal)| terminal.contains(char::is_alphanumeric))
}

/// Whether a text is such a prefix and a UUID.
pub fn has_id(text: &str, prefix: &str) -> bool {
    text.strip_prefix(prefix).is_some_and(is_id)
}

/// Returns what a successful command printed. Nothing it prints reaches this terminal.
fn run(command: Command, deadline: Instant, cancelled: &AtomicBool) -> Option<Vec<u8>> {
    outcome(command, deadline, cancelled).ok()
}

/// The same for a caller who wants the exit code of a command that failed. There is none if it could
/// not run, was given up or was killed.
pub fn outcome(
    mut command: Command,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<Vec<u8>, Option<i32>> {
    // Also not after the deadline: a command that is started may act before it can be stopped.
    if cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline {
        return Err(None);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| None)?;
    let stdout = child.stdout.take();
    // Read along, a full pipe would stop the command.
    let reader = thread::Builder::new().spawn(move || {
        let mut output = Vec::new();
        let _ = stdout?.take(1024 * 1024).read_to_end(&mut output);
        Some(output)
    });
    // Without a thread to spare there is no answer, which must not end the caller.
    let Ok(reader) = reader else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(None);
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => return Err(status.code()),
            // Something the command started may still hold the pipe, so do not wait for its end.
            Ok(Some(_)) if reader.is_finished() => {
                return reader.join().ok().flatten().ok_or(None);
            }
            Ok(_) if Instant::now() < deadline && !cancelled.load(Ordering::Relaxed) => {
                thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(None);
            }
        }
    }
}

/// Focuses panes in the background, so the view never waits. The latest jump replaces earlier ones.
/// Dropping it stops the command that still runs.
#[derive(Default)]
pub struct Jumper {
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Jumper {
    pub fn jump(&mut self, pane: Pane) {
        self.cancel();
        self.cancelled = Arc::default();
        let cancelled = Arc::clone(&self.cancelled);
        let earlier = self.worker.take();
        let worker = thread::Builder::new().spawn(move || {
            // Its command is gone before the next one starts, and joining the last covers all.
            let _ = earlier.map(JoinHandle::join);
            pane.focus(&cancelled);
        });
        self.worker = worker.ok();
    }

    /// Gives up the jump that still runs, if any.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Gives up the jump and returns once its command is gone.
    pub fn stop(&mut self) {
        self.cancel();
        // The command is killed within moments, but only if this process waits for it.
        let _ = self.worker.take().map(JoinHandle::join);
    }
}

impl Drop for Jumper {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn nothing_is_started_once_the_deadline_has_passed() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("ran");
        let touch = || {
            let mut command = Command::new("/usr/bin/touch");
            command.arg(&mark);
            command
        };
        let never = AtomicBool::new(false);
        let now = Instant::now();
        assert_eq!(outcome(touch(), now, &never), Err(None));
        assert!(!mark.exists());
        // The same command runs while there is time.
        assert!(outcome(touch(), now + Duration::from_secs(10), &never).is_ok());
        assert!(mark.exists());
    }

    const BLOCK: &str = "block:00000000-0000-7000-8000-000000000001";
    /// In capitals, as cmux writes them.
    const SURFACE: &str = "00000000-0000-4000-8000-0000000000AB";

    fn pane(vars: &[(&str, &str)]) -> Option<Pane> {
        Pane::from_vars(|name| {
            let (_, value) = vars.iter().find(|(known, _)| *known == name)?;
            Some(value.to_string())
        })
    }

    #[test]
    fn known_terminals_are_recognized_and_tmux_wins_inside_another() {
        let server = "unix:///tmp/a%20b/rex.sock";
        let rex = Pane::Rex {
            block: BLOCK.into(),
            server: Some(server.into()),
        };
        let vars = [("REX_BLOCK", BLOCK), ("REX_SERVER", server)];
        assert_eq!(pane(&vars), Some(rex));
        let tmux = Pane::Tmux {
            pane: "%12".into(),
            socket: "/tmp/a,b/default".into(),
        };
        let [block, server] = vars;
        let inside = [
            block,
            server,
            ("TMUX_PANE", "%12"),
            ("TMUX", "/tmp/a,b/default,77,0"),
        ];
        assert_eq!(pane(&inside), Some(tmux));
        assert_eq!(pane(&[]), None);
    }

    #[test]
    fn cmux_is_recognized_unless_another_terminal_runs_inside() {
        let socket = "/tmp/a b/cmux.sock";
        let vars = [("CMUX_SURFACE_ID", SURFACE), ("CMUX_SOCKET_PATH", socket)];
        let cmux = |socket: Option<&str>| Pane::Cmux {
            surface: SURFACE.into(),
            socket: socket.map(Into::into),
        };
        assert_eq!(pane(&vars), Some(cmux(Some(socket))));
        assert_eq!(pane(&vars[..1]), Some(cmux(None)));
        assert_eq!(pane(&vars[1..]), None);
        for (inner, terminal) in [
            (
                [("TMUX_PANE", "%12"), ("TMUX", "/tmp/default,77,0")],
                Some("tmux"),
            ),
            (
                [("REX_BLOCK", BLOCK), ("REX_SERVER", "unix:///tmp/rex.sock")],
                Some("rex"),
            ),
            // Inside another terminal that cannot be found again. The one around it would be wrong.
            ([("TMUX_PANE", "12"), ("TMUX", "/tmp/default,77,0")], None),
            (
                [
                    ("REX_BLOCK", "left"),
                    ("REX_SERVER", "unix:///tmp/rex.sock"),
                ],
                None,
            ),
        ] {
            let found = pane(&[inner, vars].concat());
            assert_eq!(found.as_ref().map(Pane::terminal), terminal, "{inner:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_the_parent_of_the_hook_decides_whether_there_is_a_terminal() {
        // A hook at 30, its host at 20 and the terminal program that started the host at 10.
        let table = |host: &str| format!("  1 0 ??\n 10 1 ttys001\n 20 10 {host}\n 30 20 ??\n");
        for terminal in ["ttys002", "pts/3"] {
            assert!(parent_has_terminal(&table(terminal), 30), "{terminal}");
        }
        for none in ["??", "?", "-", ""] {
            assert!(!parent_has_terminal(&table(none), 30), "{none}");
        }
        for broken in ["", "garbage", "30", "30 20 ttys002", "30 x ttys002"] {
            assert!(!parent_has_terminal(broken, 30), "{broken}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_hangs_is_given_up() {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(50);
        let mut command = Command::new("/bin/sleep");
        command.arg("10");
        assert_eq!(run(command, deadline, &AtomicBool::new(false)), None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_leaves_its_output_open_is_given_up() {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(50);
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "/bin/sleep 10 &"]);
        assert_eq!(run(command, deadline, &AtomicBool::new(false)), None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn malformed_values_are_refused() {
        let short = &BLOCK[..BLOCK.len() - 1];
        let long = format!("{BLOCK}0");
        let id = &BLOCK["block:".len()..];
        for block in ["block:", "--help", "left", short, &long, id] {
            assert_eq!(pane(&[("REX_BLOCK", block)]), None, "{block}");
        }
        let endless = format!("unix:///{}", "a".repeat(LONGEST));
        for server in [
            "--help",
            "--a://b",
            "://b",
            "studio",
            "unix:///a\nb",
            &endless,
        ] {
            let vars = [("REX_BLOCK", BLOCK), ("REX_SERVER", server)];
            assert_eq!(pane(&vars), None, "{server}");
        }
        for id in ["%", "12", "%1;x", "%-1", "%12345678901", "-t"] {
            let vars = [("TMUX_PANE", id), ("TMUX", "/tmp/default,1,0")];
            assert_eq!(pane(&vars), None, "{id}");
        }
        for tmux in ["default,1,0", ",1,0", "-S,1,0", "/tmp/a\x1b,1,0"] {
            let vars = [("TMUX_PANE", "%1"), ("TMUX", tmux)];
            assert_eq!(pane(&vars), None, "{tmux}");
        }
        assert_eq!(pane(&[("TMUX_PANE", "%1")]), None);
        let (short, long) = (&SURFACE[1..], format!("{SURFACE}0"));
        for surface in ["surface:4", "4", "--help", "a\nb", short, &long] {
            assert_eq!(pane(&[("CMUX_SURFACE_ID", surface)]), None, "{surface}");
        }
        let endless = format!("/{}", "a".repeat(LONGEST));
        for socket in [
            "--help",
            "cmux.sock",
            "127.0.0.1:4000",
            "/tmp/a\x1b",
            &endless,
        ] {
            let vars = [("CMUX_SURFACE_ID", SURFACE), ("CMUX_SOCKET_PATH", socket)];
            assert_eq!(pane(&vars), None, "{socket}");
        }
    }
}
