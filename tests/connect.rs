//! Runs the real binary to check how it adds its hooks to the settings of Claude Code and removes them.
//! Every run gets a home and a config directory of its own.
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
const EVENTS: [&str; 6] = [
    "UserPromptSubmit",
    "PostToolUse",
    "PostToolUseFailure",
    "Notification",
    "Stop",
    "SessionEnd",
];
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
    root: TempDir,
}

struct Ran {
    ok: bool,
    out: String,
    err: String,
}

impl Setup {
    fn new() -> Self {
        Self {
            root: tempdir().unwrap(),
        }
    }

    fn with(settings: &str) -> Self {
        let setup = Self::new();
        fs::create_dir(setup.config()).unwrap();
        fs::write(setup.settings(), settings).unwrap();
        setup
    }

    fn config(&self) -> PathBuf {
        self.root.path().join("config")
    }

    fn settings(&self) -> PathBuf {
        self.config().join("settings.json")
    }

    fn backup(&self) -> PathBuf {
        self.config().join("settings.json.buddy-backup")
    }

    fn command(&self, args: &[&str]) -> Command {
        let home = self.root.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let mut command = Command::new(BUDDY);
        command
            .args(args)
            .current_dir(self.root.path())
            .env("HOME", home)
            .env("CLAUDE_CONFIG_DIR", self.config())
            .env("BUDDY_HOME", self.root.path().join("data"));
        command
    }

    fn run(&self, args: &[&str]) -> Ran {
        run(self.command(args))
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

/// The command this binary writes. Only plain characters are left alone by the shell.
fn own() -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+,@%:".contains(c);
    let program = if BUDDY.chars().all(is_plain) {
        BUDDY.into()
    } else {
        format!("'{BUDDY}'")
    };
    format!("{program} hook claude 2>/dev/null || true")
}

/// The group that Buddy adds for an event.
fn group(event: &str) -> Value {
    let mut hook = json!({"type": "command", "command": own()});
    if event != "SessionEnd" {
        hook["timeout"] = 5.into();
    }
    let mut group = json!({"hooks": [hook]});
    if event == "Notification" {
        group["matcher"] = "permission_prompt|elicitation_dialog|elicitation_url_dialog".into();
    }
    group
}

/// The entries in the docs that a user can paste.
fn documented() -> Value {
    let docs = include_str!("../docs/agent-integration.md");
    let section = docs.split("#### By hand").nth(1).unwrap();
    let block = section.split("```json").nth(1).unwrap();
    serde_json::from_str(block.split("```").next().unwrap()).unwrap()
}

#[test]
fn a_fresh_directory_gets_the_file_with_exactly_the_six_entries() {
    let setup = Setup::new();
    let out = setup.ok(&["connect", "claude", "--yes"]);
    let hooks = setup.json()["hooks"].clone();
    assert_eq!(keys(&setup.json()), ["hooks"]);
    assert_eq!(keys(&hooks), EVENTS);
    for event in EVENTS {
        assert_eq!(hooks[event], json!([group(event)]), "{event}");
        assert!(out.contains(&format!("Add to {event}:\n    {}", own())));
    }
    assert!(out.contains(setup.settings().to_str().unwrap()), "{out}");
    assert!(out.contains("will be created"), "{out}");
    assert_eq!(setup.files(), ["settings.json"]);
}

#[test]
fn without_a_config_directory_in_the_environment_it_is_the_one_in_the_home() {
    for unset in [true, false] {
        let setup = Setup::new();
        let mut command = setup.command(&["connect", "claude", "--yes"]);
        if unset {
            command.env_remove("CLAUDE_CONFIG_DIR");
        } else {
            command.env("CLAUDE_CONFIG_DIR", "");
        }
        assert!(run(command).ok);
        let file = setup.root.path().join("home/.claude/settings.json");
        assert_eq!(keys(&read(&file)["hooks"]), EVENTS);
        assert!(!setup.config().exists());
    }
}

#[test]
fn everything_else_in_the_file_stays_and_keeps_its_order() {
    let setup = Setup::with(BUSY);
    let before = setup.json();
    let out = setup.ok(&["connect", "claude", "--yes"]);
    let after = setup.json();
    assert_eq!(keys(&after), ["model", "env", "hooks", "alpha"]);
    assert_eq!(keys(&after["env"]), ["ZED", "ALPHA"]);
    assert_eq!(after["alpha"], before["alpha"]);
    let events = keys(&after["hooks"]);
    assert_eq!(events[..4], ["Stop", "PreToolUse", "PreCompact", "Setup"]);
    for event in ["PreToolUse", "PreCompact", "Setup"] {
        assert_eq!(after["hooks"][event], before["hooks"][event], "{event}");
    }
    let stop = json!([before["hooks"]["Stop"][0], group("Stop")]);
    assert_eq!(after["hooks"]["Stop"], stop);

    // The indentation and the last line break stay, but short lists are spread out.
    assert!(setup.text().starts_with("{\n    \"model\""));
    assert!(setup.text().ends_with("}\n"));
    assert!(out.contains("Line breaks and spaces in the file will change."));
    assert_eq!(fs::read_to_string(setup.backup()).unwrap(), BUSY);
    assert!(out.contains("settings.json.buddy-backup"), "{out}");
    assert_eq!(
        setup.files(),
        ["settings.json", "settings.json.buddy-backup"]
    );
}

#[test]
fn repeating_changes_nothing_and_asks_nothing() {
    let setup = Setup::with(BUSY);
    setup.ok(&["connect", "claude", "--yes"]);
    let text = setup.text();
    // Without --yes and without a terminal, a question would fail.
    let out = setup.ok(&["connect", "claude"]);
    assert!(out.contains("already connected"), "{out}");
    assert_eq!(setup.text(), text);
    assert_eq!(fs::read_to_string(setup.backup()).unwrap(), BUSY);
}

#[test]
fn entries_pasted_from_the_docs_are_updated_and_not_duplicated() {
    let mut pasted = documented();
    assert_eq!(keys(&pasted["hooks"]), EVENTS);
    let setup = Setup::with(&pasted.to_string());
    let out = setup.ok(&["connect", "claude", "--yes"]);
    assert_eq!(out.matches("from buddy hook claude\n").count(), 6, "{out}");
    assert!(!out.contains("Add to"), "{out}");
    for event in EVENTS {
        pasted["hooks"][event][0]["hooks"][0]["command"] = own().into();
        assert_eq!(pasted["hooks"][event], json!([group(event)]), "{event}");
    }
    assert_eq!(setup.json(), pasted);
}

#[test]
fn an_entry_with_another_path_is_updated_in_place() {
    let old = "\"/old place/buddy\" hook claude 2>/dev/null || true";
    let settings = json!({"hooks": {"Stop": [{"matcher": "x", "hooks": [
        {"type": "command", "command": "first"},
        {"type": "command", "command": old, "timeout": 3, "statusMessage": "hm"},
        {"type": "command", "command": "last"},
    ]}]}});
    let setup = Setup::with(&settings.to_string());
    let out = setup.ok(&["connect", "claude", "--yes"]);
    let change = format!("Change in Stop:\n    from {old}\n    to   {}\n", own());
    assert!(out.contains(&change), "{out}");
    let mut expected = settings["hooks"]["Stop"].clone();
    expected[0]["hooks"][1]["command"] = own().into();
    assert_eq!(setup.json()["hooks"]["Stop"], expected);
}

#[test]
fn a_hook_that_only_mentions_buddy_is_not_its_own() {
    let stop = json!([{"hooks": [
        {"type": "command", "command": "notify 'buddy hook claude'"},
        {"type": "command", "command": "buddy hook claude; say done"},
        {"type": "command", "command": "/opt/buddy/run hook claude"},
        {"type": "command", "command": "buddy hook codex"},
        {"type": "prompt", "command": "buddy hook claude"},
        {"type": "command"},
    ]}]);
    let settings = json!({"hooks": {"Stop": stop}});
    let setup = Setup::with(&settings.to_string());
    assert!(setup.ok(&["disconnect", "claude"]).contains("no entries"));
    let out = setup.ok(&["connect", "claude", "--yes"]);
    assert!(!out.contains("Change in"), "{out}");
    let expected = json!([stop[0], group("Stop")]);
    assert_eq!(setup.json()["hooks"]["Stop"], expected);
    setup.ok(&["disconnect", "claude", "--yes"]);
    assert_eq!(setup.json(), settings);
}

#[test]
fn a_file_it_does_not_understand_is_refused_and_untouched() {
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
            let setup = Setup::with(settings);
            let ran = setup.run(&[action, "claude", "--yes"]);
            assert!(!ran.ok, "{settings}");
            assert_eq!(ran.out, "", "{settings}");
            assert!(ran.err.starts_with(&format!("buddy {action}: ")));
            assert!(ran.err.contains(why), "{settings}: {}", ran.err);
            assert!(ran.err.contains("settings.json"), "{}", ran.err);
            assert_eq!(setup.text(), settings);
            assert_eq!(setup.files(), ["settings.json"]);
        }
    }
}

#[test]
fn a_link_survives_and_the_file_it_leads_to_changes() {
    let setup = Setup::new();
    let shared = setup.root.path().join("shared");
    let other = setup.root.path().join("other");
    for directory in [&shared, &other, &setup.config()] {
        fs::create_dir(directory).unwrap();
    }
    let target = shared.join("claude.json");
    fs::write(&target, BUSY).unwrap();
    // One of them relative, as people make them.
    symlink("../shared/claude.json", setup.settings()).unwrap();
    symlink(&target, other.join("settings.json")).unwrap();

    let out = setup.ok(&["connect", "claude", "--yes"]);
    let real = fs::canonicalize(&target).unwrap();
    assert!(
        out.contains(&format!("It leads to:   {}", real.display())),
        "{out}"
    );
    let is_link = |path: &Path| fs::symlink_metadata(path).unwrap().is_symlink();
    assert!(is_link(&setup.settings()) && is_link(&other.join("settings.json")));
    assert!(!is_link(&target));
    let connected = read(&target);
    assert_eq!(connected["hooks"]["Stop"][1], group("Stop"));
    assert_eq!(read(&other.join("settings.json")), connected);
    let backup = shared.join("claude.json.buddy-backup");
    assert_eq!(fs::read_to_string(backup).unwrap(), BUSY);
    assert_eq!(setup.files(), ["settings.json"]);

    let mut second = setup.command(&["connect", "claude"]);
    second.env("CLAUDE_CONFIG_DIR", &other);
    assert!(run(second).out.contains("already connected"));

    setup.ok(&["disconnect", "claude", "--yes"]);
    assert!(is_link(&setup.settings()));
    assert_eq!(read(&target), serde_json::from_str::<Value>(BUSY).unwrap());
}

#[test]
fn a_link_to_nothing_is_refused() {
    let setup = Setup::new();
    fs::create_dir(setup.config()).unwrap();
    symlink("nowhere.json", setup.settings()).unwrap();
    let ran = setup.run(&["connect", "claude", "--yes"]);
    assert!(!ran.ok && ran.err.contains("link"), "{}", ran.err);
    assert_eq!(setup.files(), ["settings.json"]);
}

#[test]
fn the_permissions_stay_also_on_the_backup() {
    for mode in [0o600, 0o640, 0o664] {
        let setup = Setup::with("{}");
        fs::set_permissions(setup.settings(), Permissions::from_mode(mode)).unwrap();
        setup.ok(&["connect", "claude", "--yes"]);
        for file in [setup.settings(), setup.backup()] {
            let found = fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(found, mode, "{}", file.display());
        }
    }
}

#[test]
fn the_backup_holds_what_was_there_before_the_last_change() {
    let setup = Setup::with(BUSY);
    setup.ok(&["connect", "claude", "--yes"]);
    let connected = setup.text();
    setup.ok(&["disconnect", "claude", "--yes"]);
    assert_eq!(fs::read_to_string(setup.backup()).unwrap(), connected);
}

#[test]
fn without_a_terminal_and_without_yes_nothing_changes() {
    let fresh = Setup::new();
    let ran = fresh.run(&["connect", "claude"]);
    assert!(!ran.ok);
    assert!(ran.out.contains("Add to Stop:"), "{}", ran.out);
    assert!(ran.err.contains("--yes"), "{}", ran.err);
    assert!(!fresh.config().exists());

    let setup = Setup::with(BUSY);
    assert!(!setup.run(&["connect", "claude"]).ok);
    assert_eq!(setup.text(), BUSY);
    setup.ok(&["connect", "claude", "--yes"]);
    let connected = setup.text();
    let ran = setup.run(&["disconnect", "claude"]);
    assert!(!ran.ok && ran.out.contains("Remove from Stop:"));
    assert_eq!(setup.text(), connected);
}

#[test]
fn only_a_clear_yes_in_the_terminal_writes() {
    let setup = Setup::with(BUSY);
    // The last one is the end of input.
    for no in ["n\n", "\n", "yikes\n", "\x04"] {
        assert!(setup.answer(&["connect", "claude"], no.as_bytes()));
        assert_eq!(setup.text(), BUSY, "{no:?}");
        assert_eq!(setup.files(), ["settings.json"]);
    }
    assert!(setup.answer(&["connect", "claude"], b"y\n"));
    assert_eq!(setup.json()["hooks"]["Stop"][1], group("Stop"));
    let connected = setup.text();
    assert!(setup.answer(&["disconnect", "claude"], b"\n"));
    assert_eq!(setup.text(), connected);
    assert!(setup.answer(&["disconnect", "claude"], b"Yes\n"));
    assert_eq!(setup.json(), serde_json::from_str::<Value>(BUSY).unwrap());
}

#[test]
fn a_file_that_changes_during_the_question_is_not_overwritten() {
    let setup = Setup::with(BUSY);
    let (mut child, _tty, master) = spawn(setup.command(&["connect", "claude"]), true);
    let output = read_in_background(master.try_clone().unwrap());
    assert!(wait_for(&output, QUESTION));
    fs::write(setup.settings(), "{}").unwrap();
    write(&master, b"y\n").unwrap();
    assert!(!wait(&mut child).success());
    assert_eq!(setup.text(), "{}");
    assert_eq!(setup.files(), ["settings.json"]);
}

#[test]
fn a_path_that_leads_elsewhere_after_the_question_is_not_written() {
    let (first, second) = ("first.json", "second.json");
    // What the settings are before and after the question: a link to a file, or a file of their own.
    for (before, after) in [
        (Some(first), Some(second)),
        (None, Some(second)),
        (Some(first), None),
    ] {
        let setup = Setup::with(BUSY);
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
        let (mut child, _tty, master) = spawn(setup.command(&["connect", "claude"]), true);
        let output = read_in_background(master.try_clone().unwrap());
        assert!(wait_for(&output, QUESTION));
        // The content is the same everywhere, so only the path tells.
        place(after);
        write(&master, b"y\n").unwrap();
        assert!(wait_for(&output, b"leads to another file"));
        assert!(!wait(&mut child).success(), "{before:?} {after:?}");
        assert_eq!(setup.files(), [first, second, "settings.json"]);
        for name in [first, second, "settings.json"] {
            let text = fs::read_to_string(setup.config().join(name)).unwrap();
            assert_eq!(text, BUSY, "{name}");
        }
        let link = fs::read_link(setup.settings()).ok();
        assert_eq!(link, after.map(PathBuf::from));
    }
}

#[test]
fn connecting_and_disconnecting_gives_back_the_same_content() {
    for settings in [BUSY, "{}", "{\n\t\"b\": 1,\n\t\"a\": 2\n}"] {
        let setup = Setup::with(settings);
        setup.ok(&["connect", "claude", "--yes"]);
        setup.ok(&["disconnect", "claude", "--yes"]);
        let original: Value = serde_json::from_str(settings).unwrap();
        // As text, because comparing objects ignores the order.
        assert_eq!(setup.json().to_string(), original.to_string());
        if settings != BUSY {
            assert_eq!(setup.text(), settings);
        }
        let out = setup.ok(&["disconnect", "claude"]);
        assert!(out.contains("no entries"), "{out}");
    }
}

#[test]
fn disconnecting_tidies_only_what_it_emptied() {
    let buddy = |command: &str| json!({"type": "command", "command": command});
    let other = json!({"type": "command", "command": "say done"});
    let settings = json!({"z": 1, "hooks": {
        "Stop": [
            {"matcher": "", "hooks": []},
            {"hooks": [buddy("buddy hook claude")]},
            {"hooks": [buddy("/old/buddy hook claude"), other]},
        ],
        "SubagentStop": [{"hooks": [buddy("buddy hook claude")]}],
        "SessionEnd": [],
    }, "a": 2});
    let setup = Setup::with(&settings.to_string());
    let out = setup.ok(&["disconnect", "claude", "--yes"]);
    assert_eq!(out.matches("Remove from").count(), 3, "{out}");
    let expected = json!({"z": 1, "hooks": {
        "Stop": [{"matcher": "", "hooks": []}, {"hooks": [other]}],
        "SessionEnd": [],
    }, "a": 2});
    assert_eq!(setup.json().to_string(), expected.to_string());
}

#[test]
fn an_option_names_another_file() {
    let setup = Setup::with(BUSY);
    let args = ["claude", "--file", "project/.claude/settings.json", "--yes"];
    setup.ok(&[&["connect"], &args[..]].concat());
    let file = setup.root.path().join("project/.claude/settings.json");
    assert_eq!(keys(&read(&file)["hooks"]), EVENTS);
    setup.ok(&[&["disconnect"], &args[..]].concat());
    assert_eq!(read(&file), json!({}));
    assert_eq!(setup.text(), BUSY);
}

#[test]
fn a_binary_with_another_name_or_an_unusual_path() {
    let setup = Setup::new();
    let directory = setup.root.path().join("it's a place");
    fs::create_dir(&directory).unwrap();
    let start = |name: &str| {
        let program = directory.join(name);
        fs::copy(BUDDY, &program).unwrap();
        let mut command = Command::new(program);
        let like = setup.command(&[]);
        for (name, value) in like.get_envs() {
            command.env(name, value.unwrap());
        }
        command.args(["connect", "claude", "--yes"]);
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
}
