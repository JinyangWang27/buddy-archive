//! The terminal pane a session lives in, and how to bring it to the front.
//!
//! A pane is only ever read from the environment of this device's own processes or from its own record,
//! never from an event.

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
/// Stands for a variable that is set to something that is not text.
const NOT_TEXT: &str = "\0";
/// Longest server address or socket path worth keeping.
const LONGEST: usize = 1024;
/// The workspace in which the shell of a cmux surface started. Only the strip needs it.
pub const WORKSPACE: &str = "CMUX_WORKSPACE_ID";
/// Every variable that decides about a pane or the place of its strip. Nothing else is taken from the
/// environment of another process.
pub const VARIABLES: [&str; 8] = [
    "TERM_PROGRAM",
    "TMUX_PANE",
    "TMUX",
    "REX_BLOCK",
    "REX_SERVER",
    "CMUX_SURFACE_ID",
    "CMUX_SOCKET_PATH",
    WORKSPACE,
];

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

type Vars<'a> = &'a dyn Fn(&str) -> Option<String>;

/// How a terminal shows in the environment.
struct Terminal {
    /// What it sets `TERM_PROGRAM` to. Programs started from a terminal inherit its variables, also
    /// other terminals and editors, but each sets this one anew. So it names the innermost.
    program: &'static str,
    /// The variable without which there is no pane.
    marker: &'static str,
    read: fn(Vars) -> Option<Pane>,
}

/// Without `TERM_PROGRAM`, the first one whose marker is set counts. tmux usually runs inside another
/// terminal. A Rex server keeps the variables of the terminal it was started from, also those of cmux.
const TERMINALS: [Terminal; 3] = [
    Terminal {
        program: "tmux",
        marker: "TMUX_PANE",
        read: read_tmux,
    },
    Terminal {
        program: "rex",
        marker: "REX_BLOCK",
        read: read_rex,
    },
    // It draws with Ghostty and says so. A window of Ghostty itself has no surface ID.
    Terminal {
        program: "ghostty",
        marker: "CMUX_SURFACE_ID",
        read: read_cmux,
    },
];

fn read_tmux(var: Vars) -> Option<Pane> {
    Some(Pane::Tmux {
        pane: var("TMUX_PANE")?,
        // The socket path is followed by two more fields and may contain commas itself.
        socket: var("TMUX")?.rsplitn(3, ',').last()?.to_string(),
    })
}

fn read_rex(var: Vars) -> Option<Pane> {
    Some(Pane::Rex {
        block: var("REX_BLOCK")?,
        server: var("REX_SERVER"),
    })
}

fn read_cmux(var: Vars) -> Option<Pane> {
    Some(Pane::Cmux {
        surface: var("CMUX_SURFACE_ID")?,
        socket: var("CMUX_SOCKET_PATH"),
    })
}

impl Pane {
    /// The pane this process runs in, if its terminal is known.
    pub fn from_env() -> Option<Self> {
        Self::from_vars(|name| match env::var(name) {
            Ok(value) => Some(value),
            Err(env::VarError::NotPresent) => None,
            // Set, but to nothing Buddy can read. A control character never passes for a value.
            Err(env::VarError::NotUnicode(_)) => Some(NOT_TEXT.into()),
        })
    }

    /// The pane these variables name, as they are set. `var` is only asked for those in `VARIABLES`.
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Option<Self> {
        // Set to nothing or to something unreadable is not the same as not set: it names no terminal
        // that Buddy knows, so nothing that was inherited counts.
        let program = var("TERM_PROGRAM");
        let var = |name: &str| var(name).filter(|value| !value.is_empty());
        // Compared as a whole and never kept, so its shape needs no other check.
        let is_innermost = |t: &&Terminal| program.as_deref().is_none_or(|name| name == t.program);
        TERMINALS
            .iter()
            .filter(is_innermost)
            .find(|terminal| var(terminal.marker).is_some())
            .and_then(|terminal| (terminal.read)(&var))
            .filter(Self::is_valid)
    }

    /// What a process has to find in its environment to open a strip beside this pane: each of `VARIABLES`
    /// with its value, or without one if it must not be set. `None` if there can be no strip.
    pub fn variables<'a>(
        &'a self,
        workspace: Option<&'a str>,
    ) -> Option<[(&'static str, Option<&'a str>); VARIABLES.len()]> {
        let values = match self {
            Self::Rex { block, server } => [
                ("TERM_PROGRAM", Some("rex")),
                ("REX_BLOCK", Some(block.as_str())),
                ("REX_SERVER", server.as_deref()),
            ]
            .to_vec(),
            Self::Cmux { surface, socket } => [
                ("TERM_PROGRAM", Some("ghostty")),
                ("CMUX_SURFACE_ID", Some(surface.as_str())),
                ("CMUX_SOCKET_PATH", socket.as_deref()),
                (WORKSPACE, Some(workspace.filter(|id| is_id(id))?)),
            ]
            .to_vec(),
            Self::Tmux { .. } => return None,
        };
        Some(VARIABLES.map(|name| {
            let value = values.iter().find(|(known, _)| *known == name);
            (name, value.and_then(|(_, value)| *value))
        }))
    }

    /// The Rex block a process belongs to that Buddy started itself, where tmux cannot be in between.
    pub fn rex_from_env() -> Option<Self> {
        read_rex(&|name| env::var(name).ok().filter(|value| !value.is_empty()))
            .filter(Self::is_valid)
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

/// Whether a text is such a prefix and a UUID.
pub fn has_id(text: &str, prefix: &str) -> bool {
    text.strip_prefix(prefix).is_some_and(is_id)
}

/// Returns what a successful command printed. Nothing it prints reaches this terminal.
pub fn run(command: Command, deadline: Instant, cancelled: &AtomicBool) -> Option<Vec<u8>> {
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

    // tmux and cmux are found by a Unix socket, whose path is not absolute on Windows.
    #[cfg(unix)]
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

    // tmux and cmux are found by a Unix socket, whose path is not absolute on Windows.
    #[cfg(unix)]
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

    // tmux and cmux are found by a Unix socket, whose path is not absolute on Windows.
    #[cfg(unix)]
    #[test]
    fn a_strip_is_told_its_pane_and_nothing_of_other_terminals() {
        let rex = Pane::Rex {
            block: BLOCK.into(),
            server: None,
        };
        let cmux = Pane::Cmux {
            surface: SURFACE.into(),
            socket: Some("/tmp/cmux.sock".into()),
        };
        for (pane, workspace) in [(&rex, None), (&cmux, Some(SURFACE))] {
            let variables = pane.variables(workspace).unwrap();
            let value = |name: &str| {
                let (_, value) = variables.iter().find(|(known, _)| *known == name)?;
                value.map(Into::into)
            };
            assert_eq!(Pane::from_vars(value).as_ref(), Some(pane));
            assert_eq!(value(WORKSPACE).as_deref(), workspace);
            for name in ["REX_BLOCK", "CMUX_SURFACE_ID"] {
                let is_own = name.to_lowercase().starts_with(pane.terminal());
                assert_eq!(value(name).is_some(), is_own, "{name}");
            }
        }
        for workspace in [None, Some(""), Some("--help")] {
            assert_eq!(cmux.variables(workspace), None);
        }
        let tmux = pane(&[("TMUX_PANE", "%1"), ("TMUX", "/tmp/default,1,0")]).unwrap();
        assert_eq!(tmux.variables(Some(SURFACE)), None);
    }

    // tmux and cmux are found by a Unix socket, whose path is not absolute on Windows.
    #[cfg(unix)]
    #[test]
    fn only_the_innermost_terminal_counts() {
        let tmux = [("TMUX_PANE", "%12"), ("TMUX", "/tmp/default,77,0")];
        let rex = [("REX_BLOCK", BLOCK), ("REX_SERVER", "unix:///tmp/rex.sock")];
        let cmux = [
            ("CMUX_SURFACE_ID", SURFACE),
            ("CMUX_SOCKET_PATH", "/tmp/cmux.sock"),
        ];
        let long = "rex".repeat(LONGEST);
        for (program, vars, terminal) in [
            ("tmux", tmux.to_vec(), Some("tmux")),
            ("rex", rex.to_vec(), Some("rex")),
            ("ghostty", cmux.to_vec(), Some("cmux")),
            // Measured in cmux, started from a Rex pane.
            ("ghostty", [rex, cmux].concat(), Some("cmux")),
            ("rex", [rex, cmux].concat(), Some("rex")),
            ("tmux", [tmux, rex].concat(), Some("tmux")),
            ("tmux", [tmux, cmux].concat(), Some("tmux")),
            // A terminal started from tmux, or a tmux before 3.2.
            ("rex", [tmux, rex].concat(), Some("rex")),
            ("ghostty", [tmux, rex, cmux].concat(), Some("cmux")),
            // The innermost one names no pane, and the others are not where the user looks.
            ("tmux", [rex, cmux].concat(), None),
            (
                "tmux",
                [("TMUX_PANE", "12"), tmux[1], rex[0]].to_vec(),
                None,
            ),
            ("rex", [tmux, cmux].concat(), None),
            ("ghostty", [tmux, rex].concat(), None),
            // Editors and other terminals, or nothing that has a pane.
            ("vscode", rex.to_vec(), None),
            ("zed", [rex, cmux].concat(), None),
            ("Apple_Terminal", tmux.to_vec(), None),
            ("iTerm.app", cmux.to_vec(), None),
            ("Rex", rex.to_vec(), None),
            ("rex ", rex.to_vec(), None),
            ("rex\n", rex.to_vec(), None),
            (&long, rex.to_vec(), None),
            // Set, but to nothing or to something that is not text.
            ("", rex.to_vec(), None),
            ("", [tmux, rex, cmux].concat(), None),
            (NOT_TEXT, cmux.to_vec(), None),
        ] {
            let found = pane(&[&[("TERM_PROGRAM", program)], &vars[..]].concat());
            let found = found.as_ref().map(Pane::terminal);
            assert_eq!(found, terminal, "{program} {vars:?}");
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
