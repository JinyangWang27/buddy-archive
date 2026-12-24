//! The commands of cmux. Everything Buddy knows about them is here.
//!
//! Only a surface ID and a socket path become arguments. A password never does. If cmux wants one, its
//! own command finds it.

use std::env;
use std::ffi::OsStr;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use crate::pane::{PATIENCE, Pane, outcome};

/// Where the app keeps its command. Only its own terminals have that directory on their `PATH`.
const BUNDLED: &str = "/Applications/cmux.app/Contents/Resources/bin/cmux";

/// One surface, which is a tab in a pane, and the socket of the app that shows it.
pub struct Cmux<'a> {
    surface: &'a str,
    socket: Option<&'a str>,
    deadline: Instant,
    cancelled: &'a AtomicBool,
}

impl<'a> Cmux<'a> {
    /// `None` for a pane of another terminal, or one that is not valid.
    pub fn of(pane: &'a Pane, cancelled: &'a AtomicBool) -> Option<Self> {
        match pane {
            Pane::Cmux { surface, socket } if pane.is_valid() => Some(Self {
                surface,
                socket: socket.as_deref(),
                deadline: Instant::now() + PATIENCE,
                cancelled,
            }),
            _ => None,
        }
    }

    /// Returns what the command printed, or its exit code if it failed with one.
    fn run<S: AsRef<OsStr>>(
        &self,
        args: impl IntoIterator<Item = S>,
    ) -> Result<Vec<u8>, Option<i32>> {
        let mut command = Command::new(program(env::var_os("PATH").as_deref()));
        if let Some(socket) = self.socket {
            command.args(["--socket", socket]);
        }
        command.args(args);
        outcome(command, self.deadline, self.cancelled)
    }

    /// Brings the surface to the front, with its workspace and window. `None` means that it may not be
    /// there.
    pub fn focus(&self) -> Option<()> {
        // cmux calls a surface a panel here.
        self.run(["focus-panel", "--panel", self.surface]).ok()?;
        Some(())
    }
}

/// The command on this `PATH`, else the one inside the app.
fn program(path: Option<&OsStr>) -> &'static str {
    let is_there = path.is_some_and(|path| {
        env::split_paths(path).any(|directory| directory.join("cmux").is_file())
    });
    if is_there { "cmux" } else { BUNDLED }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn the_command_on_the_path_comes_before_the_one_in_the_app() {
        let (empty, bin) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        fs::write(bin.path().join("cmux"), "").unwrap();
        let both = env::join_paths([empty.path(), bin.path()]).unwrap();
        assert_eq!(program(Some(&both)), "cmux");
        assert_eq!(program(Some(empty.path().as_os_str())), BUNDLED);
        assert_eq!(program(None), BUNDLED);
    }
}
