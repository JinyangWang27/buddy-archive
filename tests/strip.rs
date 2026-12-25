//! Runs the real binary to check when a strip opens beside sessions and when it closes. Rex and cmux are
//! scripts. What holds in both is tested in both.
#![cfg(unix)]

mod rex_home;
mod terminal;

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, test_kill_process};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use rex_home::move_rex_home;
use terminal::{LIMIT, read_in_background, spawn, wait, wait_for};

const BUDDY: &str = env!("CARGO_BIN_EXE_buddy");
const SERVER: &str = "unix:///tmp/a%20b/rex.sock";
const SOCKET: &str = "/tmp/a b/cmux.sock";
/// The end of the IDs of two windows, and of a block in each. For cmux, these are workspaces and surfaces.
const ONE: u32 = 1;
const TWO: u32 = 2;
/// Longer than a strip stays alone, counting the looks before and after.
const LONELY: Duration = Duration::from_secs(14);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Rex,
    Cmux,
}
use Kind::{Cmux, Rex};

impl Kind {
    /// The ID of a block as the terminal writes it.
    fn block(self, number: u32) -> String {
        match self {
            Rex => id("block", number),
            Cmux => format!("00000000-0000-4000-8000-ABCDEF{number:06}"),
        }
    }

    fn window(self, number: u32) -> String {
        match self {
            Rex => id("window", number),
            Cmux => format!("00000000-0000-4000-A000-ABCDEF{number:06}"),
        }
    }

    /// The same as Buddy remembers it.
    fn known_window(self, number: u32) -> String {
        match self {
            Rex => self.window(number),
            Cmux => format!("workspace:{}", self.window(number)),
        }
    }

    /// What the first question of every run contains.
    fn first(self) -> &'static str {
        match self {
            Rex => "|inspect|",
            Cmux => "|list-panes|",
        }
    }

    fn split(self) -> &'static str {
        match self {
            Rex => "|split|",
            Cmux => "|new-split|",
        }
    }

    /// An answer that lists these blocks as those of window one.
    fn list(self, blocks: &[String]) -> String {
        match self {
            Rex => {
                let blocks: Vec<Value> = blocks.iter().map(|id| json!({"block_id": id})).collect();
                json!({"blocks": blocks})
            }
            Cmux => {
                let pane = |id| json!({"id": pane(1), "surface_ids": [id]});
                let panes: Vec<Value> = blocks.iter().map(pane).collect();
                json!({"workspace_id": self.window(ONE), "panes": panes})
            }
        }
        .to_string()
    }
}

/// Makes a test for Rex and one for cmux of each function.
macro_rules! in_both {
    ($($name:ident)*) => {
        mod in_rex {
            $(#[test] fn $name() { super::$name(super::Rex); })*
        }
        mod in_cmux {
            $(#[test] fn $name() { super::$name(super::Cmux); })*
        }
    };
}

/// An ID like those of Rex.
fn id(kind: &str, number: u32) -> String {
    format!("{kind}:00000000-0000-7000-8000-{number:012}")
}

/// The pane of the surface with this number in cmux.
fn pane(number: u32) -> String {
    format!("00000000-0000-4000-9000-ABCDEF{number:06}")
}

/// Keeps a file per block with its window and label, named after its ID. `split` adds one, numbered
/// from 101. The files `fail`, `hang` and `answer` make it misbehave, and `list` only
/// when it is asked for the blocks of a window.
const REX_SCRIPT: &str = r#"
line=rex; for arg; do line="$line|$arg"; done
echo "$line" >>"$DESK/calls"
echo GARBAGE >&2
if [ -e "$DESK/hang" ]; then
  echo $$ >"$DESK/pid.new"; /bin/mv "$DESK/pid.new" "$DESK/pid"
  exec /bin/sleep 30
fi
if [ -e "$DESK/fail" ]; then exit 1; fi
if [ -e "$DESK/answer" ]; then /bin/cat "$DESK/answer"; exit; fi
shift 3
command="$1 $2"
while [ $# -gt 0 ]; do
  case "$1" in
    -s) block="$2"; shift;;
    -w) wanted="$2"; shift;;
    --label=*) new="${1#--label=}";;
    --) break;;
  esac
  shift
done
if [ ! -e "$DESK/blocks/$block" ]; then exit 3; fi
read -r window label <"$DESK/blocks/$block"
case "$command" in
  "block inspect")
    echo "{\"session_id\":\"x\",\"block\":{\"block_id\":\"$block\",\"window_id\":\"$window\"}}";;
  "block ls")
    if [ -e "$DESK/list" ]; then /bin/cat "$DESK/list"; exit; fi
    comma=; echo '{"blocks":['
    for file in "$DESK"/blocks/*; do
      read -r window label <"$file"
      if [ "$window" = "$wanted" ]; then
        echo "$comma{\"block_id\":\"${file##*/}\",\"label\":\"$label\"}"; comma=,
      fi
    done
    echo ']}';;
  "block call") echo '{"columns":183,"rows":66}';;
  "split "*)
    # Time enough for another run to look at the window.
    /bin/sleep 0.2
    number=101
    while [ -e "$DESK/blocks/block:00000000-0000-7000-8000-000000000$number" ]; do
      number=$((number + 1))
    done
    created="block:00000000-0000-7000-8000-000000000$number"
    echo "$window $new" >"$DESK/blocks/$created"
    echo "{\"block_ids\":[\"$created\"]}";;
  *) exit 1;;
esac
"#;

/// Keeps a file per surface with its workspace, named after its ID. The panes of a workspace are 326 points
/// high and one below the other. While the file `hidden` is there, they are nowhere. The other files make
/// it misbehave as Rex does, and `stuck` only when a pane should change its size.
const CMUX_SCRIPT: &str = r#"
line=cmux; for arg; do line="$line|$arg"; done
echo "$line" >>"$DESK/calls"
echo GARBAGE >&2
if [ -e "$DESK/hang" ]; then
  echo $$ >"$DESK/pid.new"; /bin/mv "$DESK/pid.new" "$DESK/pid"
  exec /bin/sleep 30
fi
if [ -e "$DESK/fail" ]; then
  echo "Error: ERROR: Access denied - only processes started inside cmux can connect" >&2; exit 1
fi
if [ -e "$DESK/answer" ]; then /bin/cat "$DESK/answer"; exit; fi
while :; do
  case "$1" in --socket|--id-format) shift 2;; --json) shift;; *) break;; esac
done
command="$1"
while [ $# -gt 0 ]; do
  case "$1" in
    --workspace) wanted="$2"; shift;;
    --surface) surface="$2"; shift;;
    --command|--focus|--pane|--amount) shift;;
  esac
  shift
done
case "$command" in
  list-panes)
    echo "$CMUX_SURFACE_ID" >>"$DESK/looks"
    if [ -e "$DESK/list" ]; then /bin/cat "$DESK/list"; exit; fi
    comma=; y=0; high=326; if [ -e "$DESK/hidden" ]; then high=0; fi
    echo "{\"workspace_id\":\"$wanted\",\"panes\":["
    for file in "$DESK"/surfaces/*; do
      read -r workspace label <"$file"
      if [ "$workspace" = "$wanted" ]; then
        name="${file##*/}"
        echo "$comma{\"id\":\"00000000-0000-4000-9000-${name##*-}\",\"surface_ids\":[\"$name\"],"
        echo "\"pixel_frame\":{\"x\":0,\"y\":$y,\"width\":800,\"height\":$high.0}}"
        comma=,; y=$((y + high))
      fi
    done
    echo ']}';;
  new-split)
    if [ ! -e "$DESK/surfaces/$surface" ]; then exit 1; fi
    # Time enough for another run to look at the workspace.
    /bin/sleep 0.2
    number=101
    while [ -e "$DESK/surfaces/00000000-0000-4000-8000-ABCDEF000$number" ]; do
      number=$((number + 1))
    done
    created="00000000-0000-4000-8000-ABCDEF000$number"
    echo "$wanted shell" >"$DESK/surfaces/$created"
    echo "{\"surface_id\":\"$created\",\"workspace_id\":\"$wanted\"}";;
  resize-pane) if [ -e "$DESK/stuck" ]; then exit 1; fi; echo OK;;
  *) exit 1;;
esac
"#;

/// A device whose terminal has two windows with a block each.
struct Desk {
    dir: TempDir,
    kind: Kind,
}

impl Desk {
    fn new(kind: Kind) -> Self {
        let desk = Self {
            dir: tempdir().unwrap(),
            kind,
        };
        for dir in ["home", "bin", "blocks", "surfaces"] {
            fs::create_dir(desk.path(dir)).unwrap();
        }
        for (name, body) in [("rex", REX_SCRIPT), ("cmux", CMUX_SCRIPT)] {
            let file = desk.path(&format!("bin/{name}"));
            let script = format!("#!/bin/sh\nDESK='{}'\n{body}", desk.dir.path().display());
            fs::write(&file, script).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            // The first start of a new script takes macOS up to half a second.
            Command::new(&file)
                .args(["", "", "", "", ""])
                .output()
                .unwrap();
        }
        fs::remove_file(desk.path("calls")).unwrap();
        desk.place(ONE, ONE, "shell");
        desk.place(TWO, TWO, "shell");
        desk
    }

    fn with_strips(kind: Kind) -> Self {
        let desk = Self::new(kind);
        desk.strip(&["on"]);
        desk
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn block_file(&self, block: u32) -> PathBuf {
        let dir = match self.kind {
            Rex => "blocks",
            Cmux => "surfaces",
        };
        self.path(dir).join(self.kind.block(block))
    }

    fn place(&self, block: u32, window: u32, label: &str) {
        let line = format!("{} {label}\n", self.kind.window(window));
        fs::write(self.block_file(block), line).unwrap();
    }

    fn close(&self, block: u32) {
        fs::remove_file(self.block_file(block)).unwrap();
    }

    /// `buddy` in a block of window one, able to find only the scripts.
    fn buddy(&self, block: &str) -> Command {
        self.buddy_in(ONE, block)
    }

    fn buddy_in(&self, window: u32, block: &str) -> Command {
        let mut command = Command::new(BUDDY);
        command
            .env_remove("TMUX_PANE")
            .env_remove("TMUX")
            .env("BUDDY_HOME", self.path("home"))
            .env("HOME", self.path("person"))
            .env("PATH", self.path("bin"))
            .env("REX_SERVER", SERVER);
        match self.kind {
            Rex => command
                .env_remove("CMUX_SURFACE_ID")
                .env("TERM_PROGRAM", "rex")
                .env("REX_BLOCK", block),
            // Started from a block of Rex, whose variables it passes on.
            Cmux => command
                .env("TERM_PROGRAM", "ghostty")
                .env("REX_BLOCK", id("block", ONE))
                .env("CMUX_SURFACE_ID", block)
                .env("CMUX_WORKSPACE_ID", self.kind.window(window))
                .env("CMUX_SOCKET_PATH", SOCKET),
        };
        command
    }

    /// Runs `buddy strip` and returns what it says.
    fn strip(&self, args: &[&str]) -> String {
        let mut command = self.buddy(&self.kind.block(ONE));
        let output = command.arg("strip").args(args).output().unwrap();
        assert!(output.status.success() && output.stderr.is_empty());
        String::from_utf8(output.stdout).unwrap()
    }

    fn start_hook(&self, block: &str, session: &str, event: &str) -> Child {
        // Only block two is elsewhere.
        let window = if block == self.kind.block(TWO) {
            TWO
        } else {
            ONE
        };
        let mut child = self
            .buddy_in(window, block)
            .args(["hook", "claude"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let payload = json!({"session_id": session, "cwd": "/tmp/web", "hook_event_name": event});
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(payload.to_string().as_bytes()).unwrap();
        child
    }

    fn hook(&self, block: u32, session: &str, event: &str) {
        finish(self.start_hook(&self.kind.block(block), session, event));
    }

    /// The calls that contain all of these.
    fn calls(&self, wanted: &str) -> Vec<String> {
        let calls = fs::read_to_string(self.path("calls")).unwrap_or_default();
        let calls = calls.lines().filter(|call| call.contains(wanted));
        calls.map(String::from).collect()
    }

    fn splits(&self) -> usize {
        self.calls(self.kind.split()).len()
    }

    /// Runs a hook and waits until the run it started is over.
    fn hook_and_settle(&self, block: u32, session: &str, event: &str) {
        let before = self.calls(self.kind.first()).len();
        self.hook(block, session, event);
        self.settle(before + 1);
    }

    /// Waits until that many runs have looked for their window and are over. They hold a lock from
    /// before the look until their end.
    fn settle(&self, runs: usize) {
        until("the runs to look", || {
            self.calls(self.kind.first()).len() >= runs
        });
        self.until_unlocked();
    }

    fn until_unlocked(&self) {
        let lock = File::open(self.path("home/strips.lock")).unwrap();
        until("the runs to end", || lock.try_lock().is_ok());
    }

    /// The state of the strip of each window, by the number of the window.
    fn known(&self) -> Vec<(String, String)> {
        let text = fs::read(self.path("home/strips.json")).unwrap_or(b"[]".into());
        let strips: Vec<Value> = serde_json::from_slice(&text).unwrap();
        let field = |strip: &Value, name: &str| strip[name].as_str().unwrap().to_string();
        let strips = strips.iter();
        strips
            .map(|s| (field(s, "window"), field(s, "state")))
            .collect()
    }

    /// Shows a strip in a terminal of its own, as Rex would for a block that `split` made.
    fn show(&self, block: u32) -> Strip {
        let mut command = self.buddy(&self.kind.block(block));
        command.args(["watch", "--strip"]);
        let (child, tty, keys) = spawn(command, true);
        let output = read_in_background(keys.try_clone().unwrap());
        assert!(wait_for(&output, b"\x1b[?1049h"), "never drew the view");
        Strip {
            child,
            terminal: Some((tty, keys, output)),
        }
    }

    /// How often the strip or the session in this block asked what is there.
    fn looks(&self, block: u32) -> usize {
        let own = self.kind.block(block);
        match self.kind {
            Rex => self.calls(&format!("|ls|-s|{own}|")).len(),
            Cmux => {
                let looks = fs::read_to_string(self.path("looks")).unwrap_or_default();
                looks.lines().filter(|line| *line == own).count()
            }
        }
    }

    /// Waits until the strip in this block has seen what is there now.
    fn until_looked(&self, block: u32) {
        // One may be under way.
        let before = self.looks(block);
        until("the strip to look", || self.looks(block) >= before + 2);
    }

    /// A strip in window one that has seen the live session there.
    fn show_beside_session(&self) -> Strip {
        self.hook_and_settle(ONE, "s1", "UserPromptSubmit");
        let strip = self.show(101);
        until("the strip to look", || self.looks(101) > 0);
        strip
    }
}

fn finish(child: Child) {
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let quiet = output.stdout.is_empty() && output.stderr.is_empty();
    assert!(quiet, "{output:?}");
}

/// Generous, because the machine may be busy.
fn until(what: &str, mut is_true: impl FnMut() -> bool) {
    let deadline = Instant::now() + 4 * LIMIT;
    while !is_true() {
        assert!(Instant::now() < deadline, "waited in vain for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Ends with the test, also when that fails.
struct Strip {
    child: Child,
    terminal: Option<(File, File, Receiver<u8>)>,
}

impl Drop for Strip {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Strip {
    fn is_running(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    /// With `q`, or by closing its terminal.
    fn close_by_hand(&mut self, by_key: bool) {
        if by_key {
            let (_, keys, _) = self.terminal.as_mut().unwrap();
            keys.write_all(b"q").unwrap();
        } else {
            self.terminal = None;
        }
        assert!(wait(&mut self.child).success());
    }

    /// Waits until it leaves by itself. Returns how long that took.
    fn leaves(&mut self) -> Duration {
        let start = Instant::now();
        until("the strip to leave", || !self.is_running());
        assert!(self.child.wait().unwrap().success());
        start.elapsed()
    }
}

in_both! {
    a_device_opens_no_strips_until_its_user_says_so
    hooks_at_the_same_moment_open_one_strip
    a_session_that_ends_or_is_not_in_the_terminal_itself_opens_nothing
    a_terminal_that_hangs_or_fails_does_not_hold_up_the_hook
    a_strip_closed_by_hand_stays_away_until_strips_are_turned_on_again
    a_strip_closed_by_hand_after_the_last_session_ended_stays_away_too
    a_list_of_blocks_that_cannot_be_true_changes_nothing
    turning_strips_on_again_keeps_those_that_are_open_and_forgets_closed_ones
    a_strip_does_not_leave_before_it_could_say_so
    a_strip_leaves_some_time_after_the_last_session_and_may_come_back
    a_strip_stays_while_a_session_lives_beside_it_also_across_a_restart
    turning_strips_off_closes_them_soon_even_if_the_terminal_hangs
}

fn a_device_opens_no_strips_until_its_user_says_so(kind: Kind) {
    let desk = Desk::new(kind);
    assert!(desk.strip(&[]).starts_with("The strip is off."));
    assert_eq!(fs::read_dir(desk.path("home")).unwrap().count(), 0);
    desk.hook(ONE, "s1", "UserPromptSubmit");
    // Time enough for a run that should not start.
    thread::sleep(Duration::from_millis(300));
    assert!(desk.calls("").is_empty());
    let mut names: Vec<_> = fs::read_dir(desk.path("home"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["device-id", "events", "panes.json", "panes.lock"]);

    assert!(desk.strip(&["on"]).starts_with("The strip is on."));
    for args in [&[][..], &["status"]] {
        assert!(desk.strip(args).starts_with("The strip is on."));
    }
    desk.hook_and_settle(ONE, "s1", "Stop");
    assert_eq!(desk.splits(), 1);
    assert!(desk.strip(&["off"]).starts_with("The strip is off."));
    assert!(desk.strip(&["status"]).starts_with("The strip is off."));
    let before = desk.calls("").len();
    desk.hook(TWO, "s2", "Stop");
    thread::sleep(Duration::from_millis(300));
    assert_eq!(desk.calls("").len(), before);
}

#[test]
fn a_window_gets_one_strip_below_the_session_without_the_focus() {
    let desk = Desk::with_strips(Rex);
    desk.hook_and_settle(ONE, "s1", "UserPromptSubmit");
    let (block, window) = (id("block", ONE), id("window", ONE));
    let rex = format!("rex|-S|{SERVER}|--autostart=false");
    let home = desk.path("home");
    let expected = [
        format!("{rex}|block|inspect|-s|{block}|{block}|--json"),
        format!("{rex}|block|ls|-s|{block}|-w|{window}|--json"),
        format!("{rex}|block|call|-s|{block}|-b|{block}|size"),
        format!(
            "{rex}|split|-s|{block}|-b|{block}|--split=below|--focus=false|--shell=none|--ratio=13|\
             --label=buddy strip|--env|BUDDY_HOME={}|--env|PATH|--env|SSH_AUTH_SOCK|--json|--|\
             {BUDDY}|watch|--strip",
            home.display()
        ),
    ];
    assert_eq!(desk.calls(""), expected);

    // Another event, and another session beside it.
    desk.hook_and_settle(ONE, "s1", "Stop");
    desk.place(3, ONE, "shell");
    desk.hook_and_settle(3, "s2", "UserPromptSubmit");
    assert_eq!(desk.splits(), 1);
    // The user gave the strip another name.
    desk.place(101, ONE, "beach");
    desk.hook_and_settle(ONE, "s1", "UserPromptSubmit");
    assert_eq!(desk.splits(), 1);
    // Its entry is lost, but the name is still there.
    desk.place(101, ONE, "buddy strip");
    fs::remove_file(desk.path("home/strips.json")).unwrap();
    desk.hook_and_settle(ONE, "s1", "Stop");
    assert_eq!(desk.splits(), 1);

    desk.hook_and_settle(TWO, "s3", "UserPromptSubmit");
    let splits = desk.calls("|split|");
    assert_eq!(splits.len(), 2);
    assert!(splits[1].contains(&format!("|-b|{}|", id("block", TWO))));
}

#[test]
fn a_strip_opens_and_looks_around_where_rex_is_not_on_the_path() {
    let desk = Desk::with_strips(Rex);
    move_rex_home(&desk.path("bin/rex"), &desk.path("person"));
    let _strip = desk.show_beside_session();
    assert_eq!(desk.splits(), 1);
    desk.until_looked(101);
}

fn hooks_at_the_same_moment_open_one_strip(kind: Kind) {
    let desk = Desk::with_strips(kind);
    desk.place(3, ONE, "shell");
    let hooks: Vec<Child> = (0..6)
        .map(|n| {
            let block = kind.block(if n % 2 == 0 { ONE } else { 3 });
            desk.start_hook(&block, &format!("s{n}"), "UserPromptSubmit")
        })
        .collect();
    hooks.into_iter().for_each(finish);
    desk.settle(6);
    assert_eq!(desk.splits(), 1);
}

fn a_session_that_ends_or_is_not_in_the_terminal_itself_opens_nothing(kind: Kind) {
    let desk = Desk::with_strips(kind);
    desk.hook(ONE, "s1", "SessionEnd");
    let help = "--help";
    finish(desk.start_hook(help, "s1", "Stop"));
    // The hook of a session in tmux in a block.
    let mut hook = desk.buddy(&kind.block(ONE));
    let mut child = hook
        .args(["hook", "claude"])
        .env("TERM_PROGRAM", "tmux")
        .env("TMUX_PANE", "%1")
        .env("TMUX", "/tmp/tmux/default,1,0")
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let payload = br#"{"session_id":"s2","hook_event_name":"Stop"}"#;
    child.stdin.take().unwrap().write_all(payload).unwrap();
    assert!(child.wait().unwrap().success());
    // Time enough for a run that should not start.
    thread::sleep(Duration::from_millis(300));
    assert!(desk.calls("").is_empty());
}

#[test]
fn answers_that_are_not_ids_go_nowhere() {
    let block = id("block", ONE);
    for (answer, calls) in [
        ("GARBAGE".to_string(), 1),
        (
            json!({"block": {"block_id": block, "window_id": "--help"}}).to_string(),
            1,
        ),
        (
            json!({"block": {"block_id": block, "window_id": "window:1;x"}}).to_string(),
            1,
        ),
        // Another block than the one in question.
        (
            json!({"block": {"block_id": id("block", TWO), "window_id": id("window", TWO)}})
                .to_string(),
            1,
        ),
        // The second question gets this answer too, which holds no list.
        (
            json!({"block": {"block_id": block, "window_id": id("window", ONE)}}).to_string(),
            2,
        ),
        // Everything but the ID of the new block is as it should be.
        (
            json!({
                "block": {"block_id": block, "window_id": id("window", ONE)},
                "blocks": [{"block_id": block, "label": null}],
                "rows": "--help",
                "block_ids": ["--help"],
            })
            .to_string(),
            4,
        ),
    ] {
        let desk = Desk::with_strips(Rex);
        fs::write(desk.path("answer"), &answer).unwrap();
        desk.hook_and_settle(ONE, "s1", "Stop");
        let made = desk.calls("");
        assert_eq!(made.len(), calls, "{answer}");
        assert!(
            !made.iter().any(|call| call.contains("|--help")),
            "{answer}"
        );
        assert!(desk.known().is_empty(), "{answer}");
    }
}

fn a_terminal_that_hangs_or_fails_does_not_hold_up_the_hook(kind: Kind) {
    let desk = Desk::with_strips(kind);
    fs::write(desk.path("hang"), "").unwrap();
    let start = Instant::now();
    // This also waits for the end of both of its pipes.
    desk.hook(ONE, "s1", "Stop");
    let took = start.elapsed();
    let pid = desk.path("pid");
    until("the command", || pid.exists());
    // It was still there when the hook was long over, and is given up later.
    assert!(took < Duration::from_secs(4), "{took:?}");
    desk.until_unlocked();
    let command: i32 = fs::read_to_string(pid).unwrap().trim().parse().unwrap();
    let is_gone = || test_kill_process(Pid::from_raw(command).unwrap()).is_err();
    until("the command to end", is_gone);

    fs::remove_file(desk.path("hang")).unwrap();
    fs::write(desk.path("fail"), "").unwrap();
    desk.hook_and_settle(ONE, "s1", "UserPromptSubmit");
    assert_eq!(desk.splits(), 0);
    // The next event tries again.
    fs::remove_file(desk.path("fail")).unwrap();
    desk.hook_and_settle(ONE, "s1", "Stop");
    assert_eq!(desk.splits(), 1);
}

fn a_strip_closed_by_hand_stays_away_until_strips_are_turned_on_again(kind: Kind) {
    for by_key in [true, false] {
        let desk = Desk::with_strips(kind);
        let mut strip = desk.show_beside_session();
        strip.close_by_hand(by_key);
        desk.close(101);
        for event in ["Stop", "UserPromptSubmit"] {
            desk.hook_and_settle(ONE, "s1", event);
            let dismissed = (kind.known_window(ONE), "dismissed".to_string());
            assert_eq!(desk.known(), [dismissed]);
        }
        // Only there.
        desk.hook_and_settle(TWO, "s2", "Stop");
        assert_eq!(desk.splits(), 2);

        desk.strip(&["on"]);
        desk.hook_and_settle(ONE, "s1", "Stop");
        assert_eq!(desk.splits(), 3);
    }
}

fn a_strip_closed_by_hand_after_the_last_session_ended_stays_away_too(kind: Kind) {
    for by_key in [true, false] {
        let desk = Desk::with_strips(kind);
        let mut strip = desk.show_beside_session();
        desk.hook(ONE, "s1", "SessionEnd");
        desk.until_looked(101);
        assert!(strip.is_running());
        strip.close_by_hand(by_key);
        desk.close(101);
        desk.hook_and_settle(ONE, "s2", "UserPromptSubmit");
        assert_eq!(desk.splits(), 1, "{by_key}");
        let dismissed = (kind.known_window(ONE), "dismissed".to_string());
        assert_eq!(desk.known(), [dismissed], "{by_key}");
    }
}

fn a_list_of_blocks_that_cannot_be_true_changes_nothing(kind: Kind) {
    let list = |ids: &[String]| kind.list(ids);
    // Each list as the opener gets it, and as the strip does.
    let cases = [ONE, 101].map(|own| {
        [
            list(&[]),
            list(&[kind.block(TWO)]),
            list(&[kind.block(own), "--help".into()]),
        ]
    });
    let mut desks = Vec::new();
    for (for_opener, for_strip) in cases[0].iter().zip(&cases[1]) {
        let desk = Desk::with_strips(kind);
        // Without a strip, none opens.
        fs::write(desk.path("list"), for_opener).unwrap();
        desk.hook_and_settle(ONE, "s1", "UserPromptSubmit");
        assert_eq!(desk.splits(), 0, "{for_opener}");
        assert!(desk.known().is_empty(), "{for_opener}");

        fs::remove_file(desk.path("list")).unwrap();
        let strip = desk.show_beside_session();
        let open = desk.known();
        assert_eq!(open, [(kind.known_window(ONE), "open".to_string())]);
        // With one, nobody takes it for closed.
        fs::write(desk.path("list"), for_opener).unwrap();
        desk.hook_and_settle(ONE, "s1", "Stop");
        assert_eq!(desk.splits(), 1, "{for_opener}");
        assert_eq!(desk.known(), open, "{for_opener}");
        fs::write(desk.path("list"), for_strip).unwrap();
        desks.push((desk, strip, open, for_strip));
    }
    thread::sleep(LONELY);
    for (desk, strip, open, list) in &mut desks {
        assert!(strip.is_running(), "{list}");
        assert_eq!(desk.known(), *open, "{list}");
    }
}

fn turning_strips_on_again_keeps_those_that_are_open_and_forgets_closed_ones(kind: Kind) {
    let desk = Desk::with_strips(kind);
    desk.hook_and_settle(ONE, "s1", "UserPromptSubmit");
    // Only its ID tells what it is.
    desk.place(101, ONE, "beach");
    desk.strip(&["on"]);
    desk.hook_and_settle(ONE, "s1", "Stop");
    assert_eq!(desk.splits(), 1);
    // It left with `off`, or the user closed it and no event has come since.
    for (block, args) in [(101, &["off"][..]), (101, &["on"])] {
        desk.close(block);
        desk.strip(args);
        desk.strip(&["on"]);
        let before = desk.splits();
        desk.hook_and_settle(ONE, "s1", "Stop");
        assert_eq!(desk.splits(), before + 1, "{args:?}");
    }
}

fn a_strip_does_not_leave_before_it_could_say_so(kind: Kind) {
    let desk = Desk::with_strips(kind);
    let mut strip = desk.show_beside_session();
    let lock = File::open(desk.path("home/strips.lock")).unwrap();
    until("the lock", || lock.try_lock().is_ok());
    desk.hook(ONE, "s1", "SessionEnd");
    thread::sleep(LONELY);
    assert!(strip.is_running());
    let state = |state: &str| [(kind.known_window(ONE), state.to_string())];
    assert_eq!(desk.known(), state("open"));
    drop(lock);
    strip.leaves();
    assert_eq!(desk.known(), state("leaving"));
    desk.close(101);
    desk.hook_and_settle(ONE, "s2", "UserPromptSubmit");
    assert_eq!(desk.splits(), 2);
}

fn a_strip_leaves_some_time_after_the_last_session_and_may_come_back(kind: Kind) {
    let desk = Desk::with_strips(kind);
    // This one lives on in another window.
    desk.hook_and_settle(TWO, "s2", "UserPromptSubmit");
    desk.place(102, ONE, "buddy strip");
    desk.hook(ONE, "s1", "UserPromptSubmit");
    desk.hook(ONE, "s1", "SessionEnd");
    let mut strip = desk.show(102);
    let took = strip.leaves();
    assert!(took > Duration::from_secs(9), "{took:?}");
    // Looking is all it did, but for its height in cmux.
    assert!(desk.looks(102) >= 2);
    let is_look = |call: &&String| {
        ["|inspect|", "|ls|", "|list-panes|", "|resize-pane|"]
            .iter()
            .any(|known| call.contains(known))
    };
    let own = match kind {
        Rex => desk.calls(&format!("-s|{}|", kind.block(102))),
        // The first split was for the session in the other workspace.
        Cmux => desk.calls(&kind.window(ONE)),
    };
    let own = own.iter().filter(|call| !call.contains(kind.split()));
    assert!({ own }.all(|call| is_look(&call)));
    desk.close(102);
    let leaving = (kind.known_window(ONE), "leaving".to_string());
    assert!(desk.known().contains(&leaving), "{:?}", desk.known());

    let before = desk.splits();
    desk.hook_and_settle(ONE, "s3", "UserPromptSubmit");
    assert_eq!(desk.splits(), before + 1);
}

fn a_strip_stays_while_a_session_lives_beside_it_also_across_a_restart(kind: Kind) {
    let desk = Desk::with_strips(kind);
    let mut strip = desk.show_beside_session();
    desk.hook(ONE, "s1", "SessionEnd");
    desk.until_looked(101);
    desk.hook(ONE, "s2", "UserPromptSubmit");
    thread::sleep(LONELY);
    assert!(strip.is_running());
    // The pane of the session closes without a word from the agent.
    desk.close(ONE);
    strip.leaves();
    assert_eq!(desk.splits(), 1);
}

#[test]
fn a_strip_stays_when_rex_does_not_answer_and_leaves_without_its_block() {
    let desk = Desk::with_strips(Rex);
    desk.place(101, ONE, "buddy strip");
    // No session is there, but the strip cannot know.
    desk.hook(ONE, "s1", "SessionEnd");
    fs::write(desk.path("fail"), "").unwrap();
    let mut strip = desk.show(101);
    thread::sleep(LONELY);
    assert!(strip.is_running());
    desk.close(101);
    fs::remove_file(desk.path("fail")).unwrap();
    let took = strip.leaves();
    assert!(took < Duration::from_secs(9), "{took:?}");
}

fn turning_strips_off_closes_them_soon_even_if_the_terminal_hangs(kind: Kind) {
    let desk = Desk::with_strips(kind);
    let mut strip = desk.show_beside_session();
    desk.strip(&["off"]);
    let took = strip.leaves();
    assert!(took < Duration::from_secs(4), "{took:?}");

    desk.strip(&["on"]);
    fs::write(desk.path("hang"), "").unwrap();
    let mut strip = desk.show(101);
    let pid = desk.path("pid");
    until("the command", || pid.exists());
    desk.strip(&["off"]);
    strip.leaves();
    // Nothing is left of the command, not even a zombie.
    let command: i32 = fs::read_to_string(pid).unwrap().trim().parse().unwrap();
    assert!(test_kill_process(Pid::from_raw(command).unwrap()).is_err());
}

#[test]
fn a_workspace_gets_one_strip_below_the_session_without_the_focus() {
    let desk = Desk::with_strips(Cmux);
    desk.hook_and_settle(ONE, "s1", "UserPromptSubmit");
    let (surface, workspace) = (Cmux.block(ONE), Cmux.window(ONE));
    let cmux = format!("cmux|--socket|{SOCKET}|--json|--id-format|uuids");
    let home = desk.path("home");
    let line = format!(
        "exec /usr/bin/env BUDDY_HOME={} {BUDDY} watch --strip",
        home.display()
    );
    let expected = [
        format!("{cmux}|list-panes|--workspace|{workspace}"),
        format!(
            "{cmux}|new-split|down|--workspace|{workspace}|--surface|{surface}|\
             --command|{line}|--focus|false"
        ),
    ];
    assert_eq!(desk.calls(""), expected);

    // Another event, and another session beside it.
    desk.hook_and_settle(ONE, "s1", "Stop");
    desk.place(3, ONE, "shell");
    desk.hook_and_settle(3, "s2", "UserPromptSubmit");
    assert_eq!(desk.splits(), 1);
    desk.hook_and_settle(TWO, "s3", "UserPromptSubmit");
    let splits = desk.calls("|new-split|");
    assert_eq!(splits.len(), 2);
    assert!(splits[1].contains(&format!("|--surface|{}|", Cmux.block(TWO))));
}

#[test]
fn answers_of_cmux_that_are_not_ids_go_nowhere() {
    let (own, workspace) = (Cmux.block(ONE), Cmux.window(ONE));
    let list = |workspace: &str, pane: &str| {
        json!({
            "workspace_id": workspace,
            "panes": [{"id": pane, "surface_ids": [own]}],
            // Everything but the ID of the new surface is as it should be.
            "surface_id": "--help",
        })
        .to_string()
    };
    for (answer, calls) in [
        ("GARBAGE".to_string(), 1),
        (list("--help", &pane(1)), 1),
        // Another workspace than the one in question.
        (list(&Cmux.window(TWO), &pane(1)), 1),
        (list(&workspace, "pane:1"), 1),
        (list(&workspace, &pane(1)), 2),
    ] {
        let desk = Desk::with_strips(Cmux);
        fs::write(desk.path("answer"), &answer).unwrap();
        desk.hook_and_settle(ONE, "s1", "Stop");
        let made = desk.calls("");
        assert_eq!(made.len(), calls, "{answer}");
        assert!(!made.iter().any(|call| call.contains("|--help")));
        assert!(desk.known().is_empty(), "{answer}");
    }
}

#[test]
fn without_a_proper_workspace_nothing_is_asked() {
    let desk = Desk::with_strips(Cmux);
    for workspace in ["", "workspace:1", "--help"] {
        let mut child = desk
            .buddy(&Cmux.block(ONE))
            .args(["hook", "claude"])
            .env("CMUX_WORKSPACE_ID", workspace)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let payload = br#"{"session_id":"s1","hook_event_name":"Stop"}"#;
        child.stdin.take().unwrap().write_all(payload).unwrap();
        assert!(child.wait().unwrap().success());
    }
    // Time enough for the runs that find no workspace.
    thread::sleep(Duration::from_millis(500));
    assert!(desk.calls("").is_empty());
}

#[test]
fn a_strip_in_cmux_gives_the_pane_above_what_it_does_not_need() {
    let desk = Desk::with_strips(Cmux);
    fs::write(desk.path("hidden"), "").unwrap();
    let mut strip = desk.show_beside_session();
    // However long nobody looks at the workspace, that is no reason to give up.
    until("some looks", || desk.looks(101) >= 5);
    assert!(desk.calls("|resize-pane|").is_empty());
    fs::remove_file(desk.path("hidden")).unwrap();
    until("the new height", || !desk.calls("|resize-pane|").is_empty());
    // The terminal of the test has 10 rows, and the strip may keep 40 percent of 652 points.
    let expected = format!(
        "cmux|--socket|{SOCKET}|resize-pane|--pane|{}|--workspace|{}|-D|--amount|65",
        pane(ONE),
        Cmux.window(ONE)
    );
    desk.until_looked(101);
    assert_eq!(desk.calls("|resize-pane|"), [expected]);
    assert!(strip.is_running());
}

#[test]
fn a_strip_in_cmux_that_cannot_change_its_height_soon_gives_up() {
    let desk = Desk::with_strips(Cmux);
    fs::write(desk.path("stuck"), "").unwrap();
    let mut strip = desk.show_beside_session();
    until("some looks", || desk.looks(101) >= 5);
    assert_eq!(desk.calls("|resize-pane|").len(), 3);
    assert!(strip.is_running());
}

#[test]
fn a_strip_in_cmux_stays_while_cmux_refuses_it() {
    let desk = Desk::with_strips(Cmux);
    desk.place(101, ONE, "shell");
    // No session is there, but the strip cannot know.
    desk.hook(ONE, "s1", "SessionEnd");
    fs::write(desk.path("fail"), "").unwrap();
    let mut strip = desk.show(101);
    thread::sleep(LONELY);
    assert!(strip.is_running());
    fs::remove_file(desk.path("fail")).unwrap();
    let took = strip.leaves();
    assert!(took > Duration::from_secs(9), "{took:?}");
    // The refusals did not use up its attempts.
    assert_eq!(desk.calls("|resize-pane|").len(), 1);
}

#[test]
fn both_terminals_share_a_record_that_an_older_version_began() {
    let mut desk = Desk::with_strips(Rex);
    // As the version before cmux wrote it: a strip that is there, and one that the user closed.
    let old = json!([
        {"window": id("window", ONE), "block": id("block", 101), "state": "open"},
        {"window": id("window", TWO), "block": id("block", 102), "state": "dismissed"},
    ]);
    fs::write(desk.path("home/strips.json"), old.to_string()).unwrap();
    desk.place(101, ONE, "beach");
    for block in [ONE, TWO] {
        desk.hook_and_settle(block, "s1", "Stop");
    }
    assert_eq!(desk.splits(), 0);

    desk.kind = Cmux;
    desk.place(ONE, ONE, "shell");
    desk.hook_and_settle(ONE, "s2", "Stop");
    assert_eq!(desk.splits(), 1);
    let state = |window: String, state: &str| (window, state.to_string());
    let rex = [
        state(id("window", ONE), "open"),
        state(id("window", TWO), "dismissed"),
    ];
    let open = state(Cmux.known_window(ONE), "open");
    assert_eq!(desk.known(), [&rex[..], &[open]].concat());
    // Closed here says nothing about there.
    desk.close(101);
    desk.hook_and_settle(ONE, "s2", "Stop");
    let dismissed = state(Cmux.known_window(ONE), "dismissed");
    assert_eq!(desk.known(), [&rex[..], &[dismissed]].concat());
    desk.kind = Rex;
    desk.hook_and_settle(ONE, "s1", "Stop");
    assert_eq!(desk.splits(), 0);
}
