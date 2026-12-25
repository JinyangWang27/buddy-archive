//! The commands of cmux. Everything Buddy knows about them is here.
//!
//! What cmux prints is checked before it is used. Only UUIDs, the socket path, a number and the command of
//! the strip become arguments. A password never does. If cmux wants one, its own command finds it.

use std::cell::OnceCell;
use std::env;
use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use serde_json::Value;

use crate::entries::quoted;
use crate::pane::{PATIENCE, Pane, WORKSPACE, outcome};
use crate::store::is_id;
use crate::strip::{ARGS, Around, Block, Fit, LARGEST_SHARE, Launch, ROWS, Terminal};

/// Where the app keeps its command. Only its own terminals have that directory on their `PATH`.
const BUNDLED: &str = "/Applications/cmux.app/Contents/Resources/bin/cmux";

/// Makes a command answer in JSON with IDs that last.
const JSON: [&str; 3] = ["--json", "--id-format", "uuids"];
/// Longest command cmux may type into a new terminal. If the shell is not reading yet, macOS keeps at
/// most 1024 bytes of a line.
const LONGEST_LINE: usize = 1000;
/// How far edges that touch may be apart, in points.
const NEAR: f64 = 2.0;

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

/// A surface in its workspace, for the strip.
pub struct Beside<'a> {
    cmux: Cmux<'a>,
    workspace: String,
    block: String,
    /// What `around` saw.
    panes: OnceCell<Vec<Place>>,
}

/// A pane of a workspace. It shows one of its surfaces at a time.
struct Place {
    id: String,
    surfaces: Vec<String>,
    frame: Option<Frame>,
}

/// In points, from the top left. All zero while the workspace is not the one on screen.
#[derive(Clone, Copy)]
struct Frame {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// What to do about the height of a strip.
#[derive(Debug, PartialEq)]
enum Plan {
    Keep,
    Hidden,
    /// The panes are not laid out in a way that says what to do.
    Unclear,
    /// Move the lower border of this pane down by so many points.
    Grow(String, u64),
}

impl<'a> Beside<'a> {
    /// The surface has to be the one this process runs in, or the one `strip::request` named. Its workspace
    /// is in the environment only.
    pub fn of(pane: &'a Pane, cancelled: &'a AtomicBool) -> Option<Self> {
        let cmux = Cmux::of(pane, cancelled)?;
        let workspace = env::var(WORKSPACE).ok().filter(|id| is_id(id))?;
        Some(Self {
            block: block(cmux.surface),
            workspace: workspace.to_ascii_uppercase(),
            cmux,
            panes: OnceCell::new(),
        })
    }

    fn ask(&self, args: &[&str]) -> Option<Value> {
        let answer = self.cmux.run(JSON.iter().chain(args)).ok()?;
        serde_json::from_slice(&answer).ok()
    }
}

impl Terminal for Beside<'_> {
    fn block(&self) -> &str {
        &self.block
    }

    fn block_of(&self, pane: &Pane) -> Option<String> {
        match pane {
            Pane::Cmux { surface, .. } => Some(block(surface)),
            _ => None,
        }
    }

    fn around(&self) -> Around {
        let panes = self
            .ask(&["list-panes", "--workspace", &self.workspace])
            .and_then(|list| places(&list, &self.workspace, self.cmux.surface));
        let Some(panes) = panes else {
            return Around::Unknown;
        };
        let surfaces = panes.iter().flat_map(|pane| &pane.surfaces);
        let blocks = surfaces.map(|surface| Block {
            id: block(surface),
            label: String::new(),
        });
        let around = Around::Window {
            window: format!("workspace:{}", self.workspace),
            blocks: blocks.collect(),
        };
        let _ = self.panes.set(panes);
        around
    }

    fn split_below(&self, _: Option<u64>, launch: &Launch) -> Option<String> {
        let line = line(launch)?;
        let created = self.ask(&[
            "new-split",
            "down",
            "--workspace",
            &self.workspace,
            "--surface",
            self.cmux.surface,
            "--command",
            &line,
            "--focus",
            "false",
        ])?;
        let created = block(&uuid(&created["surface_id"])?);
        (created != self.block).then_some(created)
    }

    fn fit(&self, rows: &dyn Fn() -> Option<u64>) -> Fit {
        let Some(panes) = self.panes.get() else {
            return Fit::Failed;
        };
        match plan(panes, self.cmux.surface, rows().unwrap_or_default()) {
            Plan::Keep => Fit::Done,
            Plan::Hidden => Fit::Hidden,
            Plan::Unclear => Fit::Failed,
            Plan::Grow(pane, points) => {
                // cmux only moves the border below or right of a pane, so this is about the one above.
                let resized = self.cmux.run([
                    "resize-pane",
                    "--pane",
                    &pane,
                    "--workspace",
                    &self.workspace,
                    "-D",
                    "--amount",
                    &points.to_string(),
                ]);
                resized.map_or(Fit::Failed, |_| Fit::Done)
            }
        }
    }
}

/// The ID of a surface as the strip's rules know it. The kind in front keeps it apart from those of Rex.
fn block(surface: &str) -> String {
    format!("surface:{}", surface.to_ascii_uppercase())
}

/// In capitals, as cmux writes them, so that they can be compared.
fn uuid(value: &Value) -> Option<String> {
    let id = value.as_str().filter(|id| is_id(id))?;
    Some(id.to_ascii_uppercase())
}

/// The panes in an answer to `list-panes`. `None` if it cannot be the whole truth: it has to be about this
/// workspace, hold this surface, and each pane and surface needs a proper ID.
fn places(list: &Value, workspace: &str, surface: &str) -> Option<Vec<Place>> {
    if uuid(&list["workspace_id"])? != workspace {
        return None;
    }
    let place = |pane: &Value| {
        let surfaces = pane["surface_ids"].as_array()?;
        let side = |name: &str| pane["pixel_frame"][name].as_f64();
        let frame = || {
            Some(Frame {
                x: side("x")?,
                y: side("y")?,
                width: side("width")?,
                height: side("height")?,
            })
        };
        Some(Place {
            id: uuid(&pane["id"])?,
            surfaces: surfaces.iter().map(uuid).collect::<Option<_>>()?,
            frame: frame(),
        })
    };
    let panes = list["panes"].as_array()?;
    let panes: Vec<Place> = panes.iter().map(place).collect::<Option<_>>()?;
    let is_own = |s: &String| s.eq_ignore_ascii_case(surface);
    let is_there = panes.iter().any(|pane| pane.surfaces.iter().any(is_own));
    is_there.then_some(panes)
}

/// How to give the pane of a strip its height. `rows` is how many it has now.
fn plan(panes: &[Place], surface: &str, rows: u64) -> Plan {
    let is_own = |s: &String| s.eq_ignore_ascii_case(surface);
    let own = panes
        .iter()
        .find(|pane| pane.surfaces.iter().any(is_own))
        .and_then(|pane| pane.frame);
    let Some(own) = own else {
        return Plan::Unclear;
    };
    if own.height <= 0.0 {
        return Plan::Hidden;
    }
    let is_near = |a: f64, b: f64| (a - b).abs() <= NEAR;
    let above = panes.iter().find_map(|pane| {
        let frame = pane.frame.filter(|frame| {
            is_near(frame.y + frame.height, own.y)
                && is_near(frame.x, own.x)
                && is_near(frame.width, own.width)
        })?;
        Some((&pane.id, frame.height))
    });
    let (Some((above, height)), 1..) = (above, rows) else {
        return Plan::Unclear;
    };
    let row = own.height / rows as f64;
    // One row more than the strip wants makes up for the padding, which takes a part of the height that is
    // not known.
    let wanted = row * (ROWS + 1) as f64;
    let most = (own.height + height) * LARGEST_SHARE as f64 / 100.0;
    let surplus = own.height - wanted.min(most);
    if surplus < row {
        return Plan::Keep;
    }
    Plan::Grow(above.clone(), surplus as u64)
}

/// The line that starts the strip. cmux types it into the login shell of the user, which may be zsh, bash
/// or fish. In all of them, `exec` replaces the shell, so the pane closes with the strip, and single quotes
/// keep everything but a backslash as it is. `env` sets the variable, because older versions of fish take
/// none in front of a command.
fn line(launch: &Launch) -> Option<String> {
    // Typed, a control character would be a key.
    let word = |path: &Path| {
        let text = path.to_str()?;
        let is_safe = !text.contains(|c: char| c == '\\' || c.is_control());
        is_safe.then(|| quoted(text))
    };
    let (program, home) = (word(&launch.program)?, word(&launch.home)?);
    let args = ARGS.join(" ");
    let line = format!("exec /usr/bin/env BUDDY_HOME={home} {program} {args}");
    (line.len() <= LONGEST_LINE).then_some(line)
}

/// The command on this `PATH`, else the one inside the app.
fn program(path: Option<&OsStr>) -> &'static str {
    let is_there = path.is_some_and(|path| {
        env::split_paths(path).any(|directory| can_run(&directory.join("cmux")))
    });
    if is_there { "cmux" } else { BUNDLED }
}

/// Whether the file is one that can be started. Another file of that name must not hide the app's.
fn can_run(file: &Path) -> bool {
    let Ok(meta) = file.metadata() else {
        return false;
    };
    #[cfg(unix)]
    let is_allowed = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
    #[cfg(not(unix))]
    let is_allowed = true;
    meta.is_file() && is_allowed
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn the_command_on_the_path_comes_before_the_one_in_the_app() {
        let (empty, bin) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let file = bin.path().join("cmux");
        fs::write(&file, "").unwrap();
        let both = env::join_paths([empty.path(), bin.path()]).unwrap();
        // A file that cannot be started does not count.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
            assert_eq!(program(Some(&both)), BUNDLED);
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(program(Some(&both)), "cmux");
        assert_eq!(program(Some(empty.path().as_os_str())), BUNDLED);
        assert_eq!(program(None), BUNDLED);
    }

    const OWN: &str = "00000000-0000-4000-8000-0000000000AB";
    const AGENT: &str = "00000000-0000-4000-8000-0000000000AC";
    const UPPER: &str = "00000000-0000-4000-9000-0000000000AC";

    fn place(id: &str, surface: &str, frame: [f64; 4]) -> Place {
        let [x, y, width, height] = frame;
        Place {
            id: id.into(),
            surfaces: vec![surface.into()],
            frame: Some(Frame {
                x,
                y,
                width,
                height,
            }),
        }
    }

    #[test]
    fn the_pane_above_takes_what_the_strip_does_not_need() {
        let grow = |points| Plan::Grow(UPPER.into(), points);
        for (above, own, rows, expected) in [
            // As measured: 18 rows in 326 points. Nine of them stay, one for the padding.
            (726.0, 326.0, 18, grow(163)),
            (526.0, 526.0, 29, grow(362)),
            // High enough already, or less than a row too high.
            (726.0, 163.0, 9, Plan::Keep),
            (726.0, 170.0, 9, Plan::Keep),
            (900.0, 90.0, 5, Plan::Keep),
            // Low panes: the strip takes at most 40 percent.
            (100.0, 100.0, 5, grow(20)),
            (0.0, 0.0, 24, Plan::Hidden),
            (726.0, 326.0, 0, Plan::Unclear),
        ] {
            let panes = [
                place(UPPER, AGENT, [10.0, 20.0, 800.0, above]),
                place(OWN, OWN, [10.0, 20.0 + above, 800.0, own]),
            ];
            assert_eq!(plan(&panes, OWN, rows), expected, "{above} {own} {rows}");
        }
    }

    #[test]
    fn a_strip_that_is_not_right_below_a_pane_keeps_its_height() {
        let own = || place(OWN, OWN, [0.0, 500.0, 800.0, 500.0]);
        for other in [
            // Below it, beside it, with a pane in between, or only half as wide.
            [0.0, 1000.0, 800.0, 500.0],
            [800.0, 500.0, 800.0, 500.0],
            [0.0, 0.0, 800.0, 400.0],
            [0.0, 0.0, 400.0, 500.0],
        ] {
            let panes = [own(), place(UPPER, AGENT, other)];
            assert_eq!(plan(&panes, OWN, 28), Plan::Unclear, "{other:?}");
        }
        // Panes in a dock have no frame.
        let mut panes = [own(), place(UPPER, AGENT, [0.0; 4])];
        panes[0].frame = None;
        assert_eq!(plan(&panes, OWN, 28), Plan::Unclear);
    }

    #[test]
    fn the_line_for_the_shell_holds_only_paths_that_every_shell_reads_alike() {
        let line = |program: &str, home: &str| {
            line(&Launch {
                program: program.into(),
                home: home.into(),
            })
        };
        let expected = "exec /usr/bin/env BUDDY_HOME=/tmp/home /bin/buddy watch --strip";
        assert_eq!(line("/bin/buddy", "/tmp/home").unwrap(), expected);
        let expected = r"exec /usr/bin/env BUDDY_HOME='/a b/$(x)' '/it'\''s;/buddy' watch --strip";
        assert_eq!(line("/it's;/buddy", "/a b/$(x)").unwrap(), expected);
        let endless = format!("/{}", "a".repeat(LONGEST_LINE));
        for path in ["/a\\b", "/a\nb", "/a\x1bb", "/a\tb", &endless] {
            assert_eq!(line("/bin/buddy", path), None, "{path:?}");
            assert_eq!(line(path, "/tmp/home"), None, "{path:?}");
        }
    }
}
