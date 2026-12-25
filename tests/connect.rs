//! Runs the real binary to check how it adds its hooks to the settings of Claude Code and Codex and removes
//! them. Every run gets a home and config directories of its own.
#![cfg(unix)]

mod terminal;

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::io::write;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

use terminal::{read_in_background, spawn, wait, wait_for};

const BUDDY: &str = env!("CARGO_BIN_EXE_buddy");
/// What differs between the agent programs. The entries come from the docs.
struct Host {
    name: &'static str,
    variable: &'static str,
    /// The config directory in the home.
    directory: &'static str,
    file: &'static str,
    backup: &'static str,
    /// The heading above the entries that a user can paste.
    heading: &'static str,
    events: &'static [&'static str],
}

const CLAUDE: Host = Host {
    name: "claude",
    variable: "CLAUDE_CONFIG_DIR",
    directory: ".claude",
    file: "settings.json",
    backup: "settings.json.buddy-backup",
    heading: "\n#### By hand\n",
    events: &[
        "UserPromptSubmit",
        "PostToolUse",
        "PostToolUseFailure",
        "Notification",
        "Stop",
        "SessionEnd",
    ],
};
const CODEX: Host = Host {
    name: "codex",
    variable: "CODEX_HOME",
    directory: ".codex",
    file: "hooks.json",
    backup: "hooks.json.buddy-backup",
    heading: "\n#### Codex hooks by hand\n",
    events: &[
        "UserPromptSubmit",
        "PostToolUse",
        "PermissionRequest",
        "PreToolUse",
        "Stop",
        "Interrupt",
        "SessionEnd",
    ],
};

impl Host {
    /// The command this binary writes. Only plain characters are left alone by the shell.
    fn own(&self) -> String {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+,@%:".contains(c);
        let program = if BUDDY.chars().all(is_plain) {
            BUDDY.into()
        } else {
            format!("'{BUDDY}'")
        };
        format!("{program} hook {} 2>/dev/null || true", self.name)
    }

    /// The entries in the docs that a user can paste.
    fn documented(&self) -> Value {
        let docs = include_str!("../docs/agent-integration.md");
        let section = docs.split(self.heading).nth(1).unwrap();
        let block = section.split("```json").nth(1).unwrap();
        serde_json::from_str(block.split("```").next().unwrap()).unwrap()
    }

    /// The group that Buddy adds for an event: the documented one with the longer command.
    fn group(&self, event: &str) -> Value {
        let mut group = self.documented()["hooks"][event][0].clone();
        group["hooks"][0]["command"] = self.own().into();
        group
    }
}

fn both(test: impl Fn(&'static Host)) {
    for host in [&CLAUDE, &CODEX] {
        println!("{}", host.name);
        test(host);
    }
}

const QUESTION: &[u8] = b"[y/N] ";

/// Other settings and the hooks of others, in an order that is not the alphabet's.
const BUSY: &str = r#"{
    "model": "opus",
    "env": { "ZED": "1", "ALPHA": "2" },
    "hooks": {
        "Stop": [
            { "matcher": "", "hooks": [{ "type": "command", "command": "say done" }] }
        ],
        "PreToolUse": [
            { "matcher": "Bash", "hooks": [{ "type": "command", "command": "check", "timeout": 9 }] }
        ],
        "PreCompact": [],
        "Setup": [{ "matcher": "init", "hooks": [] }]
    },
    "alpha": [1, 2.5, null]
}
"#;

struct Setup {
    host: &'static Host,
    root: TempDir,
}

struct Ran {
    ok: bool,
    out: String,
    err: String,
}

impl Setup {
    fn new(host: &'static Host) -> Self {
        Self {
            host,
            root: tempdir().unwrap(),
        }
    }

    fn with(host: &'static Host, settings: &str) -> Self {
        let setup = Self::new(host);
        fs::create_dir(setup.config()).unwrap();
        fs::write(setup.settings(), settings).unwrap();
        setup
    }

    fn config(&self) -> PathBuf {
        self.root.path().join("config")
    }

    fn settings(&self) -> PathBuf {
        self.config().join(self.host.file)
    }

    fn backup(&self) -> PathBuf {
        self.config().join(self.host.backup)
    }

    fn command(&self, args: &[&str]) -> Command {
        let home = self.root.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let mut command = Command::new(BUDDY);
        command
            .args(args)
            .current_dir(self.root.path())
            .env("HOME", home)
            // The one of the other host is there to be left alone.
            .env(CLAUDE.variable, self.root.path().join("other-host"))
            .env(CODEX.variable, self.root.path().join("other-host"))
            .env(self.host.variable, self.config())
            .env("BUDDY_HOME", self.root.path().join("data"));
        command
    }

    fn run(&self, args: &[&str]) -> Ran {
        let ran = run(self.command(args));
        assert!(!self.root.path().join("other-host").exists());
        ran
    }

    fn ok(&self, args: &[&str]) -> String {
        let ran = self.run(args);
        assert!(ran.ok, "{args:?}: {}{}", ran.out, ran.err);
        assert_eq!(ran.err, "", "{args:?}");
        ran.out
    }

    /// Answers the question in a terminal and returns whether the command succeeded.
    fn answer(&self, args: &[&str], keys: &[u8]) -> bool {
        let (mut child, tty, master) = spawn(self.command(args), true);
        let output = read_in_background(master.try_clone().unwrap());
        assert!(wait_for(&output, QUESTION), "no question");
        write(&master, keys).unwrap();
        let status = wait(&mut child);
        drop(tty);
        status.success()
    }

    fn text(&self) -> String {
        fs::read_to_string(self.settings()).unwrap()
    }

    fn json(&self) -> Value {
        read(&self.settings())
    }

    /// The names in the config directory.
    fn files(&self) -> Vec<String> {
        let files = fs::read_dir(self.config()).unwrap();
        let mut names: Vec<_> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn run(mut command: Command) -> Ran {
    let output = command.stdin(Stdio::null()).output().unwrap();
    Ran {
        ok: output.status.success(),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn keys(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn a_fresh_directory_gets_the_file_with_exactly_the_documented_entries() {
    both(|host| {
        let setup = Setup::new(host);
        let out = setup.ok(&["connect", host.name, "--yes"]);
        let hooks = setup.json()["hooks"].clone();
        assert_eq!(keys(&setup.json()), ["hooks"]);
        assert_eq!(keys(&hooks), host.events);
        for event in host.events {
            assert_eq!(hooks[event], json!([host.group(event)]), "{event}");
            assert!(out.contains(&format!("Add to {event}:\n    {}", host.own())));
        }
        assert!(out.contains(setup.settings().to_str().unwrap()), "{out}");
        assert!(out.contains("will be created"), "{out}");
        assert_eq!(setup.files(), [host.file]);
    });
}

#[test]
fn without_a_config_directory_in_the_environment_it_is_the_one_in_the_home() {
    both(|host| {
        for unset in [true, false] {
            let setup = Setup::new(host);
            let mut command = setup.command(&["connect", host.name, "--yes"]);
            if unset {
                command.env_remove(host.variable);
            } else {
                command.env(host.variable, "");
            }
            assert!(run(command).ok);
            let file = setup
                .root
                .path()
                .join("home")
                .join(host.directory)
                .join(host.file);
            assert_eq!(keys(&read(&file)["hooks"]), host.events);
            assert!(!setup.config().exists());
        }
    });
}

#[test]
fn everything_else_in_the_file_stays_and_keeps_its_order() {
    both(|host| {
        let setup = Setup::with(host, BUSY);
        let before = setup.json();
        let out = setup.ok(&["connect", host.name, "--yes"]);
        let after = setup.json();
        assert_eq!(keys(&after), ["model", "env", "hooks", "alpha"]);
        assert_eq!(keys(&after["env"]), ["ZED", "ALPHA"]);
        assert_eq!(after["alpha"], before["alpha"]);
        let events = keys(&after["hooks"]);
        assert_eq!(events[..4], ["Stop", "PreToolUse", "PreCompact", "Setup"]);
        for event in ["Stop", "PreToolUse", "PreCompact", "Setup"] {
            let mut expected = before["hooks"][event].clone();
            if host.events.contains(&event) {
                expected.as_array_mut().unwrap().push(host.group(event));
            }
            assert_eq!(after["hooks"][event], expected, "{event}");
        }

        // The indentation and the last line break stay, but short lists are spread out.
        assert!(setup.text().starts_with("{\n    \"model\""));
        assert!(setup.text().ends_with("}\n"));
        assert!(out.contains("Line breaks and spaces in the file will change."));
        assert_eq!(fs::read_to_string(setup.backup()).unwrap(), BUSY);
        assert!(out.contains(host.backup), "{out}");
        assert_eq!(setup.files(), [host.file, host.backup]);
    });
}

#[test]
fn repeating_changes_nothing_and_asks_nothing() {
    both(|host| {
        let setup = Setup::with(host, BUSY);
        setup.ok(&["connect", host.name, "--yes"]);
        let text = setup.text();
        // Without --yes and without a terminal, a question would fail.
        let out = setup.ok(&["connect", host.name]);
        assert!(out.contains("already connected"), "{out}");
        assert_eq!(setup.text(), text);
        assert_eq!(fs::read_to_string(setup.backup()).unwrap(), BUSY);
    });
}

#[test]
fn entries_pasted_from_the_docs_are_updated_and_not_duplicated() {
    both(|host| {
        let mut pasted = host.documented();
        assert_eq!(keys(&pasted["hooks"]), host.events);
        let setup = Setup::with(host, &pasted.to_string());
        let out = setup.ok(&["connect", host.name, "--yes"]);
        assert_eq!(
            out.matches("    from buddy hook ").count(),
            host.events.len(),
            "{out}"
        );
        assert!(!out.contains("Add to"), "{out}");
        for event in host.events {
            pasted["hooks"][event][0]["hooks"][0]["command"] = host.own().into();
            assert_eq!(
                pasted["hooks"][event],
                json!([host.group(event)]),
                "{event}"
            );
        }
        assert_eq!(setup.json(), pasted);
    });
}

#[test]
fn an_entry_with_another_path_is_updated_in_place() {
    both(|host| {
        let old = format!(
            "\"/old place/buddy\" hook {} 2>/dev/null || true",
            host.name
        );
        let settings = json!({"hooks": {"Stop": [{"matcher": "x", "hooks": [
            {"type": "command", "command": "first"},
            {"type": "command", "command": old, "timeout": 3, "statusMessage": "hm"},
            {"type": "command", "command": "last"},
        ]}]}});
        let setup = Setup::with(host, &settings.to_string());
        let out = setup.ok(&["connect", host.name, "--yes"]);
        let change = format!("Change in Stop:\n    from {old}\n    to   {}\n", host.own());
        assert!(out.contains(&change), "{out}");
        let mut expected = settings["hooks"]["Stop"].clone();
        expected[0]["hooks"][1]["command"] = host.own().into();
        assert_eq!(setup.json()["hooks"]["Stop"], expected);
    });
}

#[test]
fn a_hook_that_only_mentions_buddy_is_not_its_own() {
    both(|host| {
        let own = format!("buddy hook {}", host.name);
        let other = if host.name == "claude" {
            "codex"
        } else {
            "claude"
        };
        let stop = json!([{"hooks": [
            {"type": "command", "command": format!("notify '{own}'")},
            {"type": "command", "command": format!("{own}; say done")},
            {"type": "command", "command": format!("/opt/buddy/run hook {}", host.name)},
            {"type": "command", "command": format!("buddy hook {other}")},
            {"type": "prompt", "command": own},
            {"type": "command"},
        ]}]);
        let settings = json!({"hooks": {"Stop": stop}});
        let setup = Setup::with(host, &settings.to_string());
        assert!(setup.ok(&["disconnect", host.name]).contains("no entries"));
        let out = setup.ok(&["connect", host.name, "--yes"]);
        assert!(!out.contains("Change in"), "{out}");
        let expected = json!([stop[0], host.group("Stop")]);
        assert_eq!(setup.json()["hooks"]["Stop"], expected);
        setup.ok(&["disconnect", host.name, "--yes"]);
        assert_eq!(setup.json(), settings);
    });
}

#[test]
fn a_file_it_does_not_understand_is_refused_and_untouched() {
    both(|host| {
        for (settings, why) in [
            ("", "not valid JSON"),
            ("{ \"model\": \"opus\", }", "not valid JSON"),
            ("{} // mine", "not valid JSON"),
            ("[]", "JSON object"),
            (r#"{"a": 1, "b": 2, "a": 1}"#, "the key \"a\" appears twice"),
            (
                r#"{"hooks": {"Stop": []}, "hooks": {}}"#,
                "the key \"hooks\" appears twice",
            ),
            (
                r#"{"hooks": {"Stop": [{"hooks": [
                {"type": "command", "command": "buddy hook claude", "command": "say done"}
            ]}]}}"#,
                "the key \"command\" appears twice",
            ),
            (r#"{"hooks": null}"#, "`hooks`"),
            (r#"{"hooks": []}"#, "`hooks`"),
            (r#"{"hooks": {"Stop": {}}}"#, "`hooks.Stop`"),
            (r#"{"hooks": {"Other": ["buddy"]}}"#, "`hooks.Other`"),
            (r#"{"hooks": {"Stop": [{"matcher": ""}]}}"#, "`hooks.Stop`"),
            (r#"{"hooks": {"Stop": [{"hooks": ["x"]}]}}"#, "`hooks.Stop`"),
        ] {
            for action in ["connect", "disconnect"] {
                let setup = Setup::with(host, settings);
                let ran = setup.run(&[action, host.name, "--yes"]);
                assert!(!ran.ok, "{settings}");
                assert_eq!(ran.out, "", "{settings}");
                assert!(ran.err.starts_with(&format!("buddy {action}: ")));
                assert!(ran.err.contains(why), "{settings}: {}", ran.err);
                assert!(ran.err.contains(host.file), "{}", ran.err);
                assert_eq!(setup.text(), settings);
                assert_eq!(setup.files(), [host.file]);
            }
        }
    });
}

#[test]
fn a_link_survives_and_the_file_it_leads_to_changes() {
    both(|host| {
        let setup = Setup::new(host);
        let shared = setup.root.path().join("shared");
        let other = setup.root.path().join("other");
        for directory in [&shared, &other, &setup.config()] {
            fs::create_dir(directory).unwrap();
        }
        let target = shared.join("target.json");
        fs::write(&target, BUSY).unwrap();
        // One of them relative, as people make them.
        symlink("../shared/target.json", setup.settings()).unwrap();
        symlink(&target, other.join(host.file)).unwrap();

        let out = setup.ok(&["connect", host.name, "--yes"]);
        let real = fs::canonicalize(&target).unwrap();
        assert!(
            out.contains(&format!("It leads to:   {}", real.display())),
            "{out}"
        );
        let is_link = |path: &Path| fs::symlink_metadata(path).unwrap().is_symlink();
        assert!(is_link(&setup.settings()) && is_link(&other.join(host.file)));
        assert!(!is_link(&target));
        let connected = read(&target);
        assert_eq!(connected["hooks"]["Stop"][1], host.group("Stop"));
        assert_eq!(read(&other.join(host.file)), connected);
        let backup = shared.join("target.json.buddy-backup");
        assert_eq!(fs::read_to_string(backup).unwrap(), BUSY);
        assert_eq!(setup.files(), [host.file]);

        let mut second = setup.command(&["connect", host.name]);
        second.env(host.variable, &other);
        assert!(run(second).out.contains("already connected"));

        setup.ok(&["disconnect", host.name, "--yes"]);
        assert!(is_link(&setup.settings()));
        assert_eq!(read(&target), serde_json::from_str::<Value>(BUSY).unwrap());
    });
}

#[test]
fn a_link_to_nothing_is_refused() {
    both(|host| {
        let setup = Setup::new(host);
        fs::create_dir(setup.config()).unwrap();
        symlink("nowhere.json", setup.settings()).unwrap();
        let ran = setup.run(&["connect", host.name, "--yes"]);
        assert!(!ran.ok && ran.err.contains("link"), "{}", ran.err);
        assert_eq!(setup.files(), [host.file]);
    });
}

#[test]
fn the_permissions_stay_also_on_the_backup() {
    both(|host| {
        for mode in [0o600, 0o640, 0o664] {
            let setup = Setup::with(host, "{}");
            fs::set_permissions(setup.settings(), Permissions::from_mode(mode)).unwrap();
            setup.ok(&["connect", host.name, "--yes"]);
            for file in [setup.settings(), setup.backup()] {
                let found = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
                assert_eq!(found, mode, "{}", file.display());
            }
        }
    });
}

#[test]
fn the_backup_holds_what_was_there_before_the_last_change() {
    both(|host| {
        let setup = Setup::with(host, BUSY);
        setup.ok(&["connect", host.name, "--yes"]);
        let connected = setup.text();
        setup.ok(&["disconnect", host.name, "--yes"]);
        assert_eq!(fs::read_to_string(setup.backup()).unwrap(), connected);
    });
}

#[test]
fn without_a_terminal_and_without_yes_nothing_changes() {
    both(|host| {
        let fresh = Setup::new(host);
        let ran = fresh.run(&["connect", host.name]);
        assert!(!ran.ok);
        assert!(ran.out.contains("Add to Stop:"), "{}", ran.out);
        assert!(ran.err.contains("--yes"), "{}", ran.err);
        assert!(!fresh.config().exists());

        let setup = Setup::with(host, BUSY);
        assert!(!setup.run(&["connect", host.name]).ok);
        assert_eq!(setup.text(), BUSY);
        setup.ok(&["connect", host.name, "--yes"]);
        let connected = setup.text();
        let ran = setup.run(&["disconnect", host.name]);
        assert!(!ran.ok && ran.out.contains("Remove from Stop:"));
        assert_eq!(setup.text(), connected);
    });
}

#[test]
fn only_a_clear_yes_in_the_terminal_writes() {
    both(|host| {
        let setup = Setup::with(host, BUSY);
        // The last one is the end of input.
        for no in ["n\n", "\n", "yikes\n", "\x04"] {
            assert!(setup.answer(&["connect", host.name], no.as_bytes()));
            assert_eq!(setup.text(), BUSY, "{no:?}");
            assert_eq!(setup.files(), [host.file]);
        }
        assert!(setup.answer(&["connect", host.name], b"y\n"));
        assert_eq!(setup.json()["hooks"]["Stop"][1], host.group("Stop"));
        let connected = setup.text();
        assert!(setup.answer(&["disconnect", host.name], b"\n"));
        assert_eq!(setup.text(), connected);
        assert!(setup.answer(&["disconnect", host.name], b"Yes\n"));
        assert_eq!(setup.json(), serde_json::from_str::<Value>(BUSY).unwrap());
    });
}

#[test]
fn a_file_that_changes_during_the_question_is_not_overwritten() {
    both(|host| {
        let setup = Setup::with(host, BUSY);
        let (mut child, _tty, master) = spawn(setup.command(&["connect", host.name]), true);
        let output = read_in_background(master.try_clone().unwrap());
        assert!(wait_for(&output, QUESTION));
        fs::write(setup.settings(), "{}").unwrap();
        write(&master, b"y\n").unwrap();
        assert!(!wait(&mut child).success());
        assert_eq!(setup.text(), "{}");
        assert_eq!(setup.files(), [host.file]);
    });
}

#[test]
fn a_path_that_leads_elsewhere_after_the_question_is_not_written() {
    both(|host| {
        let (first, second) = ("a.json", "b.json");
        // What the settings are before and after the question: a link to a file, or a file of their own.
        for (before, after) in [
            (Some(first), Some(second)),
            (None, Some(second)),
            (Some(first), None),
        ] {
            let setup = Setup::with(host, BUSY);
            for name in [first, second] {
                fs::write(setup.config().join(name), BUSY).unwrap();
            }
            let place = |target: Option<&str>| {
                fs::remove_file(setup.settings()).unwrap();
                match target {
                    Some(target) => symlink(target, setup.settings()).unwrap(),
                    None => fs::write(setup.settings(), BUSY).unwrap(),
                }
            };
            place(before);
            let (mut child, _tty, master) = spawn(setup.command(&["connect", host.name]), true);
            let output = read_in_background(master.try_clone().unwrap());
            assert!(wait_for(&output, QUESTION));
            // The content is the same everywhere, so only the path tells.
            place(after);
            write(&master, b"y\n").unwrap();
            assert!(wait_for(&output, b"leads to another file"));
            assert!(!wait(&mut child).success(), "{before:?} {after:?}");
            assert_eq!(setup.files(), [first, second, host.file]);
            for name in [first, second, host.file] {
                let text = fs::read_to_string(setup.config().join(name)).unwrap();
                assert_eq!(text, BUSY, "{name}");
            }
            let link = fs::read_link(setup.settings()).ok();
            assert_eq!(link, after.map(PathBuf::from));
        }
    });
}

#[test]
fn connecting_and_disconnecting_gives_back_the_same_content() {
    both(|host| {
        for settings in [BUSY, "{}", "{\n\t\"b\": 1,\n\t\"a\": 2\n}"] {
            let setup = Setup::with(host, settings);
            setup.ok(&["connect", host.name, "--yes"]);
            setup.ok(&["disconnect", host.name, "--yes"]);
            let original: Value = serde_json::from_str(settings).unwrap();
            // As text, because comparing objects ignores the order.
            assert_eq!(setup.json().to_string(), original.to_string());
            if settings != BUSY {
                assert_eq!(setup.text(), settings);
            }
            let out = setup.ok(&["disconnect", host.name]);
            assert!(out.contains("no entries"), "{out}");
        }
    });
}

#[test]
fn disconnecting_tidies_only_what_it_emptied() {
    both(|host| {
        let buddy = |program: &str| {
            let command = format!("{program} hook {}", host.name);
            json!({"type": "command", "command": command})
        };
        let other = json!({"type": "command", "command": "say done"});
        let settings = json!({"z": 1, "hooks": {
        "Stop": [
            {"matcher": "", "hooks": []},
            {"hooks": [buddy("buddy")]},
            {"hooks": [buddy("/old/buddy"), other]},
        ],
        "SubagentStop": [{"hooks": [buddy("buddy")]}],
        "SessionEnd": [],
    }, "a": 2});
        let setup = Setup::with(host, &settings.to_string());
        let out = setup.ok(&["disconnect", host.name, "--yes"]);
        assert_eq!(out.matches("Remove from").count(), 3, "{out}");
        let expected = json!({"z": 1, "hooks": {
        "Stop": [{"matcher": "", "hooks": []}, {"hooks": [other]}],
        "SessionEnd": [],
    }, "a": 2});
        assert_eq!(setup.json().to_string(), expected.to_string());
    });
}

#[test]
fn an_option_names_another_file() {
    both(|host| {
        let setup = Setup::with(host, BUSY);
        let args = [host.name, "--file", "project/config/hooks.json", "--yes"];
        setup.ok(&[&["connect"], &args[..]].concat());
        let file = setup.root.path().join("project/config/hooks.json");
        assert_eq!(keys(&read(&file)["hooks"]), host.events);
        setup.ok(&[&["disconnect"], &args[..]].concat());
        assert_eq!(read(&file), json!({}));
        assert_eq!(setup.text(), BUSY);
    });
}

#[test]
fn a_binary_with_another_name_or_an_unusual_path() {
    both(|host| {
        let setup = Setup::new(host);
        let directory = setup.root.path().join("it's a place");
        fs::create_dir(&directory).unwrap();
        let start = |name: &str| {
            let program = directory.join(name);
            // Only once. macOS may kill a program whose file was written again after it ran.
            if !program.exists() {
                // Linux starts no file that anyone has open for writing. A copy made in this process could
                // be, by a child that another test starts meanwhile and that inherits it.
                let copy = Command::new("cp").arg(BUDDY).arg(&program).status();
                assert!(copy.unwrap().success());
            }
            let mut command = Command::new(program);
            let like = setup.command(&[]);
            for (name, value) in like.get_envs() {
                command.env(name, value.unwrap());
            }
            command.args(["connect", host.name, "--yes"]);
            command
        };
        let ran = run(start("buddy-dev"));
        assert!(!ran.ok && ran.err.contains("rename"), "{}", ran.err);
        assert!(!setup.config().exists());

        assert!(run(start("buddy")).ok);
        assert!(run(start("buddy")).out.contains("already connected"));
        // The shell finds the program behind the quotes, and the entry records an event.
        let hook = &setup.json()["hooks"]["Stop"][0]["hooks"][0]["command"];
        let payload = r#"{"hook_event_name":"Stop","session_id":"demo","cwd":"/tmp/demo"}"#;
        let script = format!("echo '{payload}' | {}", hook.as_str().unwrap());
        let mut shell = Command::new("sh");
        shell.args(["-c", &script]).env_clear();
        shell.env("HOME", setup.root.path().join("home"));
        shell.env("BUDDY_HOME", setup.root.path().join("data"));
        assert!(run(shell).ok);
        assert!(setup.root.path().join("data/events").exists());

        // Once the program is gone, the hook stays quiet and succeeds.
        fs::remove_dir_all(&directory).unwrap();
        let mut shell = Command::new("sh");
        shell.args(["-c", &script]);
        let ran = run(shell);
        assert!(ran.ok && ran.out.is_empty() && ran.err.is_empty());
    });
}

#[test]
fn trust_is_left_to_the_user_in_codex() {
    let setup = Setup::with(&CODEX, BUSY);
    let config = setup.config().join("config.toml");
    let key = format!("{}:stop:0:0", setup.settings().display());
    let trust = format!("# mine\n[hooks.state.{key:?}]\ntrusted_hash = \"sha256:1\"\n");
    fs::write(&config, &trust).unwrap();
    let steps = "Codex skips new and changed hooks until you trust them. It asks at its next start \
                 (\"Hooks need review\"), or open /hooks. Buddy cannot do this for you.\n";
    let again = "Codex skips a changed hook until you trust it again in /hooks.\n";

    let out = setup.ok(&["connect", "codex", "--yes"]);
    assert!(out.contains(steps) && !out.contains(again), "{out}");
    assert!(!setup.text().contains("trust"));
    // What was there keeps its place, which is part of the key.
    let original: Value = serde_json::from_str(BUSY).unwrap();
    for event in ["Stop", "PreToolUse"] {
        let first = &setup.json()["hooks"][event][0];
        assert_eq!(first, &original["hooks"][event][0]);
    }

    // An entry that changes has to be trusted again, and the user hears it before agreeing.
    let old = setup.text().replace(BUDDY, "/old/buddy");
    fs::write(setup.settings(), &old).unwrap();
    let ran = setup.run(&["connect", "codex"]);
    assert!(!ran.ok && ran.out.contains(again), "{}", ran.out);
    setup.ok(&["connect", "codex", "--yes"]);

    let out = setup.ok(&["disconnect", "codex", "--yes"]);
    assert!(!out.contains("trust"), "{out}");
    assert_eq!(fs::read_to_string(&config).unwrap(), trust);
    assert_eq!(setup.files(), ["config.toml", CODEX.file, CODEX.backup]);
}

#[test]
fn disconnecting_says_which_hooks_of_others_codex_may_ask_about_again() {
    let hook = |command: &str| json!({"hooks": [{"type": "command", "command": command}]});
    let settings = json!({"hooks": {
        "Stop": [hook("buddy hook codex"), hook("say done")],
        "Interrupt": [hook("say stopped"), hook("buddy hook codex")],
    }});
    let setup = Setup::with(&CODEX, &settings.to_string());
    let ran = setup.run(&["disconnect", "codex"]);
    let caution = "Hooks of others move up in Stop. Codex remembers trust by place";
    assert!(!ran.ok && ran.out.contains(caution), "{}", ran.out);
}

#[test]
fn a_repeated_connection_reminds_of_trust_only_in_codex() {
    both(|host| {
        let setup = Setup::new(host);
        assert_eq!(setup.ok(&["disconnect", host.name]).lines().count(), 1);
        setup.ok(&["connect", host.name, "--yes"]);
        let text = setup.text();
        let settings = setup.settings();
        let mut expected = format!(
            "Buddy is already connected. Nothing to change in {}.\n",
            settings.display()
        );
        if host.name == "codex" {
            expected += "Buddy cannot see whether Codex trusts these hooks. If no events arrive, open \
                         /hooks in Codex and trust them.\n";
        }
        // Without a terminal, a question would fail.
        assert_eq!(setup.ok(&["connect", host.name]), expected);
        assert_eq!(setup.text(), text);
        assert_eq!(setup.files(), [host.file]);
    });
}
