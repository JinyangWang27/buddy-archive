//! Runs the Codex hook the way the shared background server of Codex does, with stand-ins for the
//! programs that look at other processes. On Linux, Buddy reads `/proc` instead, which the unit tests
//! of `src/codex.rs` cover.
#![cfg(target_os = "macos")]

mod rex_home;

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rex_home::move_rex_home;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const SECRET: &str = "do-not-store-this";
const SESSION: &str = "00000000-0000-7000-8000-0000000000c1";
const SERVER: &str = "unix:///tmp/rex/server.sock";
/// The variables that decide about the pane. Those of the real terminal are never passed on.
const TERMINALS: [&str; 9] = [
    "TERM_PROGRAM",
    "REX_BLOCK",
    "REX_SERVER",
    "TMUX_PANE",
    "TMUX",
    "CMUX_SURFACE_ID",
    "CMUX_SOCKET_PATH",
    "CMUX_WORKSPACE_ID",
    "CMUX_SOCKET_CAPABILITY",
];

fn block(number: u32) -> String {
    format!("block:00000000-0000-7000-8000-{number:012}")
}

/// Another process, as `ps` and `lsof` describe it.
struct Process {
    terminal: &'static str,
    /// Its user ID and program.
    program: String,
    arguments: &'static str,
    environment: String,
    folder: PathBuf,
}

/// This device with a Codex server and other processes.
struct Device {
    dir: TempDir,
    processes: Vec<Process>,
}

impl Device {
    fn new() -> Self {
        let device = Self {
            dir: tempdir().unwrap(),
            processes: Vec::new(),
        };
        for name in ["bin", "home", "person", "here", "elsewhere"] {
            fs::create_dir(device.path(name)).unwrap();
        }
        // The answers are files, so that each script has to be started for the first time only once.
        device.script(
            "ps",
            r#"case "$1" in
-A) echo "$PPID 4242 ?? 0 buddy"; exec /bin/cat table ;;
-Eww) exec /bin/cat "environment-$5" ;;
-ww) exec /bin/cat "arguments-$5" ;;
esac"#,
        );
        device.script("lsof", "exec /bin/cat folders");
        device
    }

    /// Adds Codex in the terminal, started in `folder`, in Rex with this block.
    fn codex(&mut self, number: u32, folder: &str) -> &mut Process {
        let environment = format!(
            "HOME=/Users/some one KEY={SECRET} TERM_PROGRAM=rex REX_BLOCK={} REX_SERVER={SERVER} Z={SECRET}",
            block(number)
        );
        self.processes.push(Process {
            terminal: "ttys001",
            program: format!("{} codex", rustix::process::geteuid().as_raw()),
            arguments: "codex",
            environment,
            folder: self.path(folder),
        });
        self.processes.last_mut().unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Replaces a program, and starts it once. macOS takes up to half a second for the first start of a
    /// new script, which is all the time the hook gives `ps`.
    fn script(&self, name: &str, text: &str) {
        let path = self.path("bin").join(name);
        let dir = self.dir.path().display();
        let text = format!("#!/bin/sh\n[ -n \"$WARM\" ] && exit\ncd '{dir}'\n{text}\n");
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        Command::new(&path).env("WARM", "1").output().unwrap();
    }

    fn buddy(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_buddy"));
        for name in TERMINALS {
            command.env_remove(name);
        }
        command
            .env("BUDDY_HOME", self.path("home"))
            // Without a stand-in on the `PATH`, Buddy looks for `rex` below the home directory.
            .env("HOME", self.path("person"))
            .env("PATH", self.path("bin"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    /// Runs a hook in the folder `here` and checks what must hold for each. The variables are those of
    /// the host.
    fn hook(&self, host: &str, event: &str, variables: &[(&str, &str)]) {
        // The host at 4242 has no terminal.
        let mut table = String::from("4242 1 ?? 0 codex\nunreadable\n");
        let mut folders = String::new();
        for (process, pid) in self.processes.iter().zip(100..) {
            let Process {
                terminal,
                program,
                arguments,
                environment,
                folder,
            } = process;
            table += &format!("{pid} 1 {terminal} {program}\n");
            folders += &format!("p{pid}\nfcwd\nn{}\n", folder.display());
            let write = |name: &str, text: String| {
                fs::write(self.path(&format!("{name}-{pid}")), text).unwrap();
            };
            write("arguments", format!("{arguments}\n"));
            write("environment", format!("{arguments} {environment}\n"));
        }
        fs::write(self.path("table"), table).unwrap();
        fs::write(self.path("folders"), folders).unwrap();

        let mut child = self
            .buddy()
            .args(["hook", host])
            .envs(variables.iter().copied())
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        // Another way to write the same folder.
        let cwd = self.path("elsewhere/../here");
        let input = json!({"session_id": SESSION, "cwd": cwd, "hook_event_name": event});
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(input.to_string().as_bytes()).unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(text(&output), (String::new(), String::new()));
        assert_no_secret(&self.path("home"));
    }

    fn stop(&self) {
        self.hook("codex", "Stop", &[]);
    }

    /// The record of panes. A search that is over leaves nothing in it.
    fn panes(&self) -> Value {
        let panes = fs::read_to_string(self.path("home/panes.json"));
        panes.map_or(json!([]), |panes| serde_json::from_str(&panes).unwrap())
    }

    /// What happened, in the order of the log.
    fn kinds(&self) -> Vec<String> {
        let mut logs = fs::read_dir(self.path("home/events")).unwrap();
        let log = fs::read_to_string(logs.next().unwrap().unwrap().path()).unwrap();
        assert!(logs.next().is_none());
        let event = |line| serde_json::from_str::<Value>(line).unwrap();
        let kind = |event: Value| event["kind"].as_str().unwrap().to_string();
        log.lines().map(event).map(kind).collect()
    }

    fn events(&self) -> usize {
        self.kinds().len()
    }
}

fn text(output: &Output) -> (String, String) {
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
    (text(&output.stdout), text(&output.stderr))
}

fn assert_no_secret(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            assert_no_secret(&path);
        } else {
            let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
            assert!(!text.contains(SECRET), "{} holds {text}", path.display());
        }
    }
}

fn inferred(number: u32) -> Value {
    json!([{
        "host": "codex", "session": SESSION,
        "terminal": "rex", "block": block(number), "server": SERVER, "inferred": true,
    }])
}

#[test]
fn the_only_codex_in_the_folder_gives_its_pane() {
    let mut device = Device::new();
    device.codex(1, "elsewhere");
    device.codex(2, "here");
    device.stop();
    assert_eq!(device.panes(), inferred(2));
    // The server was started from a pane of its own, which says nothing.
    let block = block(9);
    let variables = [("REX_BLOCK", block.as_str()), ("REX_SERVER", SERVER)];
    device.hook("codex", "UserPromptSubmit", &variables);
    assert_eq!(device.panes(), inferred(2));
    device.hook("codex", "SessionEnd", &variables);
    assert_eq!(device.panes(), json!([]));
    assert_eq!(device.events(), 3);
}

#[test]
fn none_or_several_give_no_pane() {
    let mut device = Device::new();
    device.stop();
    assert_eq!(device.panes(), json!([]));
    device.codex(1, "elsewhere");
    device.stop();
    assert_eq!(device.panes(), json!([]));
    device.codex(2, "here");
    device.stop();
    assert_eq!(device.panes(), inferred(2));
    // An older guess does not outlive the doubt.
    device.codex(3, "here");
    device.stop();
    assert_eq!(device.panes(), json!([]));
    assert_eq!(device.events(), 4);
}

#[test]
fn other_processes_in_the_folder_do_not_count() {
    let mut device = Device::new();
    device.codex(1, "here").arguments = "/opt/bin/codex app-server --listen unix://";
    device.codex(2, "here").terminal = "??";
    device.codex(3, "here").program = "0 codex".into();
    device.codex(4, "here").program = "someone codex".into();
    let user = rustix::process::geteuid().as_raw();
    device.codex(5, "here").program = format!("{user} node");
    device.stop();
    assert_eq!(device.panes(), json!([]));
    device.codex(6, "here");
    device.stop();
    assert_eq!(device.panes(), inferred(6));
    // This one could be a server or not.
    device.codex(7, "here").arguments = "codex explain app-server";
    device.stop();
    assert_eq!(device.panes(), json!([]));
}

#[test]
fn too_many_or_unclear_answers_give_no_pane() {
    let mut device = Device::new();
    device.codex(1, "here");
    for number in 2..=8 {
        device.codex(number, "elsewhere");
    }
    device.stop();
    assert_eq!(device.panes(), inferred(1));
    device.codex(9, "elsewhere");
    device.stop();
    assert_eq!(device.panes(), json!([]));

    device.processes.truncate(1);
    let twice = format!("{} REX_BLOCK={}", device.processes[0].environment, block(2));
    device.processes[0].environment = twice;
    device.stop();
    assert_eq!(device.panes(), json!([]));
}

/// Both go through the same choice, whatever its rules are.
#[test]
fn the_variables_count_as_much_as_those_of_a_hook_in_the_terminal() {
    let block = block(1);
    let rex = [("REX_BLOCK", block.as_str()), ("REX_SERVER", SERVER)];
    let tmux = [("TMUX_PANE", "%3"), ("TMUX", "/tmp/a b/default,7,0")];
    let mut device = Device::new();
    device.codex(1, "here");
    for program in ["rex", "tmux", "ghostty", "vscode", ""] {
        for terminal in [rex.to_vec(), tmux.to_vec(), [rex, tmux].concat()] {
            let variables = [&[("TERM_PROGRAM", program)], &terminal[..]].concat();
            let join = |(name, value): &(&str, &str)| format!("{name}={value}");
            let environment: Vec<String> = variables.iter().map(join).collect();
            device.processes[0].environment = environment.join(" ");
            let record = |host: &str, variables: &[(&str, &str)]| {
                let _ = fs::remove_file(device.path("home/panes.json"));
                device.hook(host, "Stop", variables);
                device.panes()
            };
            let mut found = record("codex", &[]);
            for place in found.as_array_mut().unwrap() {
                let place = place.as_object_mut().unwrap();
                assert_eq!(place.shift_remove("inferred"), Some(json!(true)));
                place["host"] = json!("claude");
            }
            let own = record("claude", &variables);
            assert_eq!(found, own, "{variables:?}");
            if ["vscode", ""].contains(&program) {
                assert_eq!(found, json!([]), "{variables:?}");
            }
        }
    }
}

#[test]
fn a_program_that_hangs_costs_the_pane_but_not_the_event() {
    for name in ["ps", "lsof"] {
        let mut device = Device::new();
        device.codex(1, "here");
        device.script(name, "exec /bin/sleep 20");
        let start = Instant::now();
        device.stop();
        // Codex gives some hooks three seconds.
        assert!(start.elapsed() < Duration::from_millis(2500), "{name}");
        assert_eq!(device.panes(), json!([]), "{name}");
        assert_eq!(device.events(), 1, "{name}");
    }
}

#[test]
fn the_event_is_written_before_the_search() {
    let mut device = Device::new();
    device.codex(1, "here");
    let script = "/bin/cat home/events/*.jsonl > seen; exec /bin/cat folders";
    device.script("lsof", script);
    device.stop();
    assert_eq!(device.panes(), inferred(1));
    let seen = fs::read_to_string(device.path("seen")).unwrap();
    assert!(seen.ends_with("}\n") && seen.contains("finished"), "{seen}");
}

#[test]
fn a_folder_that_cannot_be_resolved_gives_no_pane() {
    let mut device = Device::new();
    device.codex(1, "here");
    device.codex(2, "gone");
    device.stop();
    assert_eq!(device.panes(), json!([]));
    assert_eq!(device.events(), 1);
}

#[test]
fn a_session_that_ends_during_the_search_gets_no_pane_and_no_strip() {
    let mut device = Device::new();
    device.codex(1, "here");
    device.script("rex", "echo \"$*\" >> calls; exit 1");
    let on = device.buddy().args(["strip", "on"]).output().unwrap();
    assert!(on.status.success());
    let end = json!({"session_id": SESSION, "cwd": "/", "hook_event_name": "SessionEnd"});
    let buddy = env!("CARGO_BIN_EXE_buddy");
    let script = format!("echo '{end}' | '{buddy}' hook codex; exec /bin/cat folders");
    device.script("lsof", &script);
    device.stop();
    assert_eq!(device.events(), 2);
    let panes = fs::read_to_string(device.path("home/panes.json")).unwrap();
    assert_eq!(panes, "[]");
    // A strip would ask Rex within a moment.
    thread::sleep(Duration::from_millis(300));
    assert!(!device.path("calls").exists());
}

/// The server was started in Rex or in another surface of cmux.
#[test]
fn a_strip_in_cmux_opens_in_the_workspace_of_the_process_that_was_found() {
    let id = |number: u32| format!("00000000-0000-4000-8000-{number:012}");
    let (surface, workspace, other) = (id(1), id(2), id(9));
    let mut device = Device::new();
    device.script(
        "cmux",
        r#"echo "$* $CMUX_WORKSPACE_ID $TERM_PROGRAM [$REX_BLOCK$REX_SERVER$CMUX_SOCKET_CAPABILITY]" >> calls; exit 1"#,
    );
    let on = device.buddy().args(["strip", "on"]).output().unwrap();
    assert!(on.status.success());
    let block = block(9);
    let of_server = [
        ("TERM_PROGRAM", "rex"),
        ("REX_BLOCK", block.as_str()),
        ("REX_SERVER", SERVER),
        ("CMUX_SURFACE_ID", other.as_str()),
        ("CMUX_SOCKET_PATH", "/tmp/other.sock"),
        ("CMUX_WORKSPACE_ID", other.as_str()),
    ];
    let environment = format!(
        "TERM_PROGRAM=ghostty CMUX_SURFACE_ID={surface} CMUX_SOCKET_PATH=/tmp/a b.sock CMUX_SOCKET_CAPABILITY={SECRET}"
    );
    let panes = json!([{
        "host": "codex", "session": SESSION,
        "terminal": "cmux", "surface": surface, "socket": "/tmp/a b.sock", "inferred": true,
    }]);

    // Without a proper workspace, the pane is good for a jump only.
    for unknown in ["", " CMUX_WORKSPACE_ID=workspace:1"] {
        device.processes.clear();
        device.codex(1, "here").environment = format!("{environment}{unknown}");
        device.hook("codex", "Stop", &of_server);
        assert_eq!(device.panes(), panes);
    }
    thread::sleep(Duration::from_millis(300));
    assert!(!device.path("calls").exists());

    device.processes[0].environment = format!("{environment} CMUX_WORKSPACE_ID={workspace}");
    device.hook("codex", "Stop", &of_server);
    assert_eq!(device.panes(), panes);
    let start = Instant::now();
    let calls = loop {
        let calls = fs::read_to_string(device.path("calls")).unwrap_or_default();
        if calls.ends_with('\n') {
            break calls;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no strip");
        thread::sleep(Duration::from_millis(20));
    };
    let expected = format!(
        "--socket /tmp/a b.sock --json --id-format uuids list-panes --workspace {workspace} {workspace} ghostty []\n"
    );
    assert_eq!(calls, expected);
}

/// A script that runs another hook of the session, once, with these variables. That one is in the process
/// group of the older hook, whose ID it gets as `LATER`.
fn later_hook(event: &str, variables: &str) -> String {
    let input = json!({"session_id": SESSION, "cwd": "/", "hook_event_name": event});
    let buddy = env!("CARGO_BIN_EXE_buddy");
    format!(
        "if [ -z \"$LATER\" ]; then echo '{input}' | LATER=$PPID {variables} '{buddy}' hook codex; fi"
    )
}

/// The older hook has pane variables, and the later one runs while it looks at the processes.
#[test]
fn a_later_hook_wins_while_the_older_one_looks_at_the_processes() {
    let (old, new) = (block(1), block(2));
    let older = [("REX_BLOCK", old.as_str()), ("REX_SERVER", SERVER)];
    let newer = format!("REX_BLOCK={new}");
    // The later hook ends the session, whose terminal would give the older one a pane again.
    // Or it records another pane.
    for (event, terminal, expected, state) in [
        ("SessionEnd", "ttys001", json!([]), "ended"),
        ("SessionEnd", "??", json!([]), "ended"),
        ("Stop", "ttys001", json!(new), "finished"),
    ] {
        let mut device = Device::new();
        device.codex(3, "here");
        let later = later_hook(event, &newer);
        let table = format!("echo \"${{LATER:-$PPID}} 4242 ??\"; echo \"4242 1 {terminal}\"");
        let script = format!(
            "case \"$1\" in -A) {later}; {table}; /bin/cat table ;; -Eww) /bin/cat \"environment-$5\" ;; *) /bin/cat \"arguments-$5\" ;; esac"
        );
        device.script("ps", &script);
        device.hook("codex", "UserPromptSubmit", &older);
        let panes = device.panes();
        let found = panes
            .get(0)
            .map_or(json!([]), |place| place["block"].clone());
        assert_eq!(found, expected, "{event} {terminal}: {panes}");
        // The last line decides about the session.
        assert_eq!(device.kinds(), ["working", state]);
        let output = device.buddy().arg("open").output().unwrap();
        let answer: Value = serde_json::from_str(&text(&output).0).unwrap();
        if state == "ended" {
            assert_eq!(answer, json!({"v": 1, "type": "nothing", "working": 0}));
        } else {
            assert_eq!(answer["type"], "opened");
        }
    }
}

/// The record says that the search is the latest, but the log says that the session is over.
#[test]
fn an_ended_session_gets_no_pane_even_if_its_search_is_on_record() {
    let mut device = Device::new();
    device.codex(1, "here");
    let later = later_hook("SessionEnd", "");
    let script = format!(
        "/bin/cp home/panes.json saved; {later}; /bin/cp saved home/panes.json; exec /bin/cat folders"
    );
    device.script("lsof", &script);
    device.stop();
    assert_eq!(device.events(), 2);
    assert_eq!(device.panes(), json!([]));
}

#[test]
fn a_jump_to_such_a_pane_says_that_it_was_inferred() {
    let mut device = Device::new();
    device.codex(1, "here").environment =
        format!("KEY={SECRET} TERM_PROGRAM=tmux TMUX_PANE=%3 TMUX=/tmp/tmux/default,7,0");
    device.script("tmux", "echo \"$*\" >> jumps");
    let open = || {
        let output = device.buddy().arg("open").output().unwrap();
        serde_json::from_str::<Value>(&text(&output).0).unwrap()
    };
    device.stop();
    let answer = open();
    assert_eq!(answer["jump"], "done", "{answer}");
    assert_eq!(answer["terminal"], "tmux");
    assert_eq!(answer["inferred"], true);
    let jumps = fs::read_to_string(device.path("jumps")).unwrap();
    assert_eq!(jumps, "-S /tmp/tmux/default switch-client -t %3\n");

    let variables = [("TMUX_PANE", "%4"), ("TMUX", "/tmp/tmux/default,7,0")];
    device.hook("claude", "Stop", &variables);
    let answer = open();
    assert_eq!(answer["jump"], "done", "{answer}");
    assert!(answer.get("inferred").is_none(), "{answer}");
}

#[test]
fn the_strip_opens_beside_the_pane_that_was_found() {
    strip_opens_beside_the_pane(|_| {});
}

/// The server of Codex has no `rex` on its `PATH`.
#[test]
fn the_strip_opens_too_if_rex_is_only_below_the_home_directory() {
    strip_opens_beside_the_pane(|device| {
        move_rex_home(&device.path("bin/rex"), &device.path("person"));
    });
}

fn strip_opens_beside_the_pane(prepare: impl FnOnce(&Device)) {
    let mut device = Device::new();
    device.codex(1, "here");
    device.script("rex", "echo \"$*\" >> calls; exit 1");
    prepare(&device);
    let on = device.buddy().args(["strip", "on"]).output().unwrap();
    assert!(on.status.success());
    let of_server = block(9);
    let variables = [
        ("REX_BLOCK", of_server.as_str()),
        ("REX_SERVER", "unix:///tmp/other.sock"),
    ];
    device.hook("codex", "Stop", &variables);
    let start = Instant::now();
    let calls = loop {
        let calls = fs::read_to_string(device.path("calls")).unwrap_or_default();
        if calls.ends_with('\n') {
            break calls;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no strip");
        thread::sleep(Duration::from_millis(20));
    };
    assert!(calls.contains(&block(1)) && calls.contains(SERVER));
    assert!(!calls.contains(&of_server) && !calls.contains("other"));
}
