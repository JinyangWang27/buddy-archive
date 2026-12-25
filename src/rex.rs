//! The commands of Rex. Everything Buddy knows about them is here.
//!
//! What Rex prints is checked before it is used, and nothing but an ID becomes an argument.

use std::env;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use serde_json::Value;

use crate::pane::{PATIENCE, Pane, has_id, outcome};
use crate::program::find;
use crate::strip::{ARGS, Around, Block, LABEL, LARGEST_SHARE, Launch, ROWS, Terminal};

/// How Rex says that there is no such block.
const NOT_FOUND: i32 = 3;
/// The strip's share of a block whose height is unknown, in percent.
const USUAL_SHARE: u64 = 20;

/// Where Rex keeps its command, below the user's home. Only its own terminals have that directory on the
/// `PATH`. On a Mac, Rex points `Current` to another version when it updates. Elsewhere, this is where its
/// install script puts it for a single user.
const IN_HOME: &str = if cfg!(target_os = "macos") {
    "Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/\
     Rex Server.app/Contents/MacOS/rex"
} else {
    ".local/bin/rex"
};

/// One block and the server that holds it, for a few commands in a row.
pub struct Rex<'a> {
    block: &'a str,
    server: Option<&'a str>,
    deadline: Instant,
    cancelled: &'a AtomicBool,
}

/// Where a block is.
enum Whereabouts {
    Window(String),
    /// It runs, but no window shows it, such as while closing it can still be undone.
    NoWindow,
    Gone,
    /// Rex did not answer, or not in a way this version understands.
    Unknown,
}

impl<'a> Rex<'a> {
    /// `None` for a pane of another terminal, or one that is not valid.
    pub fn of(pane: &'a Pane, cancelled: &'a AtomicBool) -> Option<Self> {
        match pane {
            Pane::Rex { block, server } if pane.is_valid() => Some(Self {
                block,
                server: server.as_deref(),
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
        let mut command = Command::new(find("rex", known_place()));
        if let Some(server) = self.server {
            command.args(["-S", server]);
        }
        command.arg("--autostart=false").args(args);
        outcome(command, self.deadline, self.cancelled)
    }

    /// Brings the block to the front. `None` means that it may not be there.
    pub fn focus(&self) -> Option<()> {
        // A block ID also names the session that holds it.
        self.run(["focus", "-s", self.block, self.block]).ok()?;
        // That moves the focus within the session. The app may still show another one,
        // and switching it needs the session's own ID.
        let found = self
            .run(["session", "inspect", self.block, "--json"])
            .ok()?;
        let found: Value = serde_json::from_slice(&found).ok()?;
        let session = found["session_id"].as_str()?;
        // Anything else than an ID is not passed on, and the session may then not be in front.
        if !has_id(session, "session:") {
            return None;
        }
        self.run(["do", "session.select", &format!("session_id={session}")])
            .ok()?;
        Some(())
    }

    /// The window that shows the block.
    fn whereabouts(&self) -> Whereabouts {
        let found = match self.run(["block", "inspect", "-s", self.block, self.block, "--json"]) {
            Ok(found) => found,
            Err(Some(NOT_FOUND)) => return Whereabouts::Gone,
            Err(_) => return Whereabouts::Unknown,
        };
        let found: Value = serde_json::from_slice(&found).unwrap_or_default();
        let block = &found["block"];
        if block["block_id"] != self.block {
            return Whereabouts::Unknown;
        }
        match &block["window_id"] {
            Value::Null => Whereabouts::NoWindow,
            Value::String(window) if has_id(window, "window:") => {
                Whereabouts::Window(window.clone())
            }
            _ => Whereabouts::Unknown,
        }
    }

    /// All blocks of a window that `whereabouts` returned. `None` if the answer cannot be the whole truth:
    /// this block has to be among them, and each needs a proper ID.
    fn blocks(&self, window: &str) -> Option<Vec<Block>> {
        let args = ["block", "ls", "-s", self.block, "-w", window, "--json"];
        let found: Value = serde_json::from_slice(&self.run(args).ok()?).ok()?;
        let block = |block: &Value| {
            let id = block["block_id"]
                .as_str()
                .filter(|id| has_id(id, "block:"))?;
            Some(Block {
                id: id.into(),
                label: block["label"].as_str().unwrap_or_default().into(),
            })
        };
        let blocks: Vec<Block> = found["blocks"]
            .as_array()?
            .iter()
            .map(block)
            .collect::<Option<_>>()?;
        blocks.iter().any(|b| b.id == self.block).then_some(blocks)
    }

    /// Opens a block below this one, which keeps the focus, and starts a command in it without a shell.
    /// `percent` is its share of the height. `env` holds variables to set, or to copy without a value.
    /// Returns the ID of the new block if Rex named one.
    fn split(
        &self,
        percent: u64,
        label: &str,
        env: &[OsString],
        command: &[OsString],
    ) -> Option<String> {
        let mut args: Vec<OsString> = ["split", "-s", self.block, "-b", self.block]
            .map(Into::into)
            .into();
        args.extend(["--split=below", "--focus=false", "--shell=none"].map(Into::into));
        args.push(format!("--ratio={percent}").into());
        args.push(format!("--label={label}").into());
        for variable in env {
            args.extend(["--env".into(), variable.clone()]);
        }
        args.extend(["--json".into(), "--".into()]);
        args.extend_from_slice(command);
        let created: Value = serde_json::from_slice(&self.run(args).ok()?).ok()?;
        let block = created["block_ids"][0].as_str()?;
        (has_id(block, "block:") && block != self.block).then(|| block.into())
    }
}

impl Terminal for Rex<'_> {
    fn block(&self) -> &str {
        self.block
    }

    fn block_of(&self, pane: &Pane) -> Option<String> {
        match pane {
            Pane::Rex { block, .. } => Some(block.clone()),
            _ => None,
        }
    }

    fn around(&self) -> Around {
        match self.whereabouts() {
            Whereabouts::Window(window) => match self.blocks(&window) {
                Some(blocks) => Around::Window { window, blocks },
                None => Around::Unknown,
            },
            Whereabouts::Gone => Around::Gone,
            Whereabouts::NoWindow | Whereabouts::Unknown => Around::Unknown,
        }
    }

    fn rows(&self) -> Option<u64> {
        let args = ["block", "call", "-s", self.block, "-b", self.block, "size"];
        let size: Value = serde_json::from_slice(&self.run(args).ok()?).ok()?;
        size["rows"].as_u64()
    }

    fn split_below(&self, rows: Option<u64>, launch: &Launch) -> Option<String> {
        let mut home = OsString::from("BUDDY_HOME=");
        home.push(&launch.home);
        // It starts without a shell, so it may lack what the shell of the session set up. The strip
        // needs `rex`, and syncing needs git and the keys of the user's SSH agent.
        let env = [home, "PATH".into(), "SSH_AUTH_SOCK".into()];
        let mut command = vec![launch.program.clone().into_os_string()];
        command.extend(ARGS.map(Into::into));
        self.split(share(rows), LABEL, &env, &command)
    }
}

fn known_place() -> Option<PathBuf> {
    known_place_in(env::home_dir()?)
}

/// A relative home would let the folder Buddy was started in choose what runs.
fn known_place_in(home: PathBuf) -> Option<PathBuf> {
    home.is_absolute().then(|| home.join(IN_HOME))
}

/// The strip's part of a block with this many rows, in percent.
fn share(rows: Option<u64>) -> u64 {
    rows.filter(|&rows| rows > 0)
        .map_or(USUAL_SHARE, |rows| (ROWS * 100).div_ceil(rows))
        .clamp(1, LARGEST_SHARE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_share_gives_eight_rows_and_leaves_the_agent_most_of_a_low_pane() {
        for (rows, percent) in [(66, 13), (40, 20), (24, 34), (12, 40), (1, 40), (5000, 1)] {
            assert_eq!(share(Some(rows)), percent, "{rows}");
        }
        assert_eq!(share(None), USUAL_SHARE);
        assert_eq!(share(Some(0)), USUAL_SHARE);
    }

    #[test]
    fn only_an_absolute_home_names_the_known_place() {
        assert_eq!(
            known_place_in("/home/pat".into()),
            Some(PathBuf::from("/home/pat").join(IN_HOME))
        );
        for relative in ["", ".", "home/pat", "../pat"] {
            assert_eq!(known_place_in(relative.into()), None, "{relative:?}");
        }
    }
}
