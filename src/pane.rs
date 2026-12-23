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
use serde_json::Value;

use crate::store::is_id;

/// How long the terminal's commands may take together before they are given up.
const PATIENCE: Duration = Duration::from_secs(5);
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
}

impl Pane {
    /// The pane this process runs in, if its terminal is known.
    pub fn from_env() -> Option<Self> {
        Self::from_vars(|name| env::var(name).ok().filter(|value| !value.is_empty()))
    }

    fn from_vars(var: impl Fn(&str) -> Option<String>) -> Option<Self> {
        // tmux comes first. It usually runs inside another terminal, whose variables it passes on.
        let pane = if let Some(pane) = var("TMUX_PANE") {
            // The socket path is followed by two more fields and may contain commas itself.
            let socket = var("TMUX")?.rsplitn(3, ',').last()?.to_string();
            Self::Tmux { pane, socket }
        } else {
            Self::Rex {
                block: var("REX_BLOCK")?,
                server: var("REX_SERVER"),
            }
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
        }
    }

    pub fn terminal(&self) -> &'static str {
        match self {
            Self::Rex { .. } => "rex",
            Self::Tmux { .. } => "tmux",
        }
    }

    /// Runs the terminal's own commands for a few seconds at most. `None` means that one of them failed
    /// and the pane may not be in front.
    pub fn focus(&self, cancelled: &AtomicBool) -> Option<()> {
        let deadline = Instant::now() + PATIENCE;
        match self {
            Self::Rex { block, server } => {
                let rex = |args: &[&str]| {
                    let mut command = Command::new("rex");
                    if let Some(server) = server {
                        command.args(["-S", server]);
                    }
                    command.arg("--autostart=false").args(args);
                    run(command, deadline, cancelled)
                };
                // A block ID also names the session that holds it.
                rex(&["focus", "-s", block, block])?;
                // That moves the focus within the session. The app may still show another one,
                // and switching it needs the session's own ID.
                let found = rex(&["session", "inspect", block, "--json"])?;
                let found: Value = serde_json::from_slice(&found).ok()?;
                let session = found["session_id"].as_str()?;
                // Anything else than an ID is not passed on, and the session may then not be in front.
                if !has_id(session, "session:") {
                    return None;
                }
                rex(&["do", "session.select", &format!("session_id={session}")])?;
            }
            Self::Tmux { pane, socket } => {
                let mut command = Command::new("tmux");
                // Given a pane, this changes session, window and pane.
                command.args(["-S", socket, "switch-client", "-t", pane]);
                run(command, deadline, cancelled)?;
            }
        }
        Some(())
    }
}

fn has_id(text: &str, prefix: &str) -> bool {
    text.strip_prefix(prefix).is_some_and(is_id)
}

/// Returns what a successful command printed. Nothing it prints reaches this terminal.
fn run(mut command: Command, deadline: Instant, cancelled: &AtomicBool) -> Option<Vec<u8>> {
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take();
    // Read along, a full pipe would stop the command.
    let reader = thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout?.take(1024 * 1024).read_to_end(&mut output);
        Some(output)
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => return None,
            // Something the command started may still hold the pipe, so do not wait for its end.
            Ok(Some(_)) if reader.is_finished() => return reader.join().ok()?,
            Ok(_) if Instant::now() < deadline && !cancelled.load(Ordering::Relaxed) => {
                thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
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

    const BLOCK: &str = "block:00000000-0000-7000-8000-000000000001";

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
    }
}
