//! Runs the real binary with real git against repositories in temporary directories.

#[cfg(unix)]
mod executable;

use std::ffi::OsString;
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
#[cfg(unix)]
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

#[cfg(unix)]
use executable::write_script;

const OTHER: &str = "00000000-0000-4000-8000-00000000000b";

/// How long anything that happens in the background may take.
const LIMIT: Duration = Duration::from_secs(20);

/// Every process starts here, one at a time. Otherwise one could inherit the pipe of another that is
/// just being made, and a background process would keep it open.
fn spawn(command: &mut Command) -> Child {
    static SPAWNING: Mutex<()> = Mutex::new(());
    let _alone = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
    command.spawn().unwrap()
}

fn output(command: &mut Command) -> Output {
    spawn(command).wait_with_output().unwrap()
}

fn wait_until(what: &str, mut holds: impl FnMut() -> bool) {
    let start = Instant::now();
    while !holds() {
        assert!(start.elapsed() < LIMIT, "waited in vain: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// A place with an empty bare repository and room for devices.
struct World {
    dir: TempDir,
}

impl Drop for World {
    /// Leaves no background process behind. Without a setup, each of them ends.
    fn drop(&mut self) {
        let _ = fs::remove_file(self.dir.path().join("hold"));
        let entries = fs::read_dir(self.dir.path()).unwrap();
        let homes: Vec<PathBuf> = entries.map(|entry| entry.unwrap().path()).collect();
        for home in &homes {
            let _ = fs::remove_file(home.join("sync.json"));
        }
        let start = Instant::now();
        while homes.iter().any(|home| is_syncing(home)) {
            if start.elapsed() > LIMIT {
                assert!(thread::panicking(), "a background sync does not end");
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Whether a background process works for this data directory.
fn is_syncing(home: &Path) -> bool {
    fs::File::open(home.join("sync-background.lock")).is_ok_and(|lock| lock.try_lock().is_err())
}

impl World {
    fn new() -> Self {
        let world = Self {
            dir: tempdir().unwrap(),
        };
        fs::create_dir(world.dir.path().join("person")).unwrap();
        world.repository("remote.git");
        world
    }

    fn repository(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        self.git(&["init", "--quiet", "--bare", path.to_str().unwrap()], b"");
        path
    }

    fn remote(&self) -> PathBuf {
        self.dir.path().join("remote.git")
    }

    /// Nothing of the person who runs the tests gets in, neither their settings nor their logins.
    fn isolated(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        command
            .env("HOME", self.dir.path().join("person"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("SSH_AUTH_SOCK")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn git(&self, args: &[&str], input: &[u8]) -> String {
        let mut command = self.isolated("git");
        let mut child = spawn(command.args(args).stdin(Stdio::piped()));
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {errors}");
        String::from_utf8(output.stdout).unwrap().trim_end().into()
    }

    /// Git in the remote.
    fn on_remote(&self, args: &[&str], input: &[u8]) -> String {
        let remote = self.remote();
        self.git(
            &[&["--git-dir", remote.to_str().unwrap()], args].concat(),
            input,
        )
    }

    /// Someone puts a log into the remote without Buddy.
    fn plant(&self, branch: &str, file: &str, log: &[u8]) {
        let blob = self.on_remote(&["hash-object", "-w", "--stdin"], log);
        let entry = format!("100644 blob {blob}\t{file}\n");
        let tree = self.on_remote(&["mktree"], entry.as_bytes());
        let who = ["-c", "user.name=x", "-c", "user.email=x@localhost"];
        let commit = [&who[..], &["commit-tree", "-m", "x", &tree]].concat();
        let commit = self.on_remote(&commit, b"");
        self.on_remote(
            &["update-ref", &format!("refs/heads/{branch}"), &commit],
            b"",
        );
    }

    fn branches(&self) -> Vec<String> {
        let format = "--format=%(refname:short)";
        let refs = self.on_remote(&["for-each-ref", format], b"");
        refs.lines().map(Into::into).collect()
    }

    fn device(&self, name: &str) -> Device<'_> {
        Device {
            world: self,
            home: self.dir.path().join(name),
            path: std::env::var_os("PATH").unwrap(),
        }
    }
}

struct Device<'a> {
    world: &'a World,
    home: PathBuf,
    /// Where its programs are found.
    path: OsString,
}

impl Device<'_> {
    fn command(&self, args: &[&str]) -> Command {
        let mut command = self.world.isolated(env!("CARGO_BIN_EXE_buddy"));
        for name in [
            "REX_BLOCK",
            "REX_SERVER",
            "TMUX_PANE",
            "TMUX",
            "CMUX_SURFACE_ID",
            "CMUX_SOCKET_PATH",
            "TERM_PROGRAM",
        ] {
            command.env_remove(name);
        }
        command
            .args(args)
            .env("BUDDY_HOME", &self.home)
            .env("PATH", &self.path);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        output(&mut self.command(args))
    }

    /// Runs a command that must succeed without a complaint. Returns what it printed.
    fn ok(&self, args: &[&str]) -> String {
        let output = self.run(args);
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success(), "{args:?}: {errors}");
        assert_eq!(errors, "", "{args:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// Runs a command that must fail. Returns the one line it complained with.
    fn fails(&self, args: &[&str]) -> String {
        failure(self.run(args))
    }

    fn set_up(&self) -> String {
        let remote = self.world.remote();
        self.ok(&["sync", "git", remote.to_str().unwrap()])
    }

    /// Records an event as if sync were not set up, so that nothing happens by itself.
    fn ask(&self, session: &str) {
        let (setup, away) = (self.home.join("sync.json"), self.home.join("away"));
        let is_set_up = setup.exists();
        if is_set_up {
            fs::rename(&setup, &away).unwrap();
        }
        self.hook(session);
        if is_set_up {
            fs::rename(&away, &setup).unwrap();
        }
    }

    /// Runs a hook as an agent does. Returns once both of its pipes are closed.
    fn hook(&self, session: &str) {
        let payload = json!({
            "hook_event_name": "Notification",
            "notification_type": "permission_prompt",
            "session_id": session,
            "cwd": format!("/tmp/{session}"),
        });
        let mut command = self.command(&["hook", "claude"]);
        let mut child = spawn(command.stdin(Stdio::piped()));
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(payload.to_string().as_bytes()).unwrap();
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
    }

    /// The bottles as `buddy watch` lists them.
    fn bottles(&self) -> String {
        self.ok(&["watch"])
    }

    fn id(&self) -> String {
        fs::read_to_string(self.home.join("device-id")).unwrap()
    }

    fn log_path(&self, device: &str) -> PathBuf {
        self.home.join(format!("events/{device}.jsonl"))
    }

    fn log(&self, device: &str) -> Option<String> {
        fs::read_to_string(self.log_path(device)).ok()
    }

    /// The lines of a log that must exist. A copy may order their fields differently.
    fn events(&self, device: &str) -> Vec<Value> {
        let log = self.log(device).unwrap();
        log.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn branch(&self) -> String {
        format!("device/{}", self.id())
    }
}

fn failure(output: Output) -> String {
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{errors}");
    assert!(output.stdout.is_empty());
    assert!(errors.starts_with("buddy sync: "), "{errors}");
    assert_eq!(errors.lines().count(), 1, "{errors}");
    errors
}

fn line(device: &str, id: &str) -> String {
    let event = json!({
        "v": 1, "id": id, "device": device, "device_label": "desk", "at": 1, "host": "claude",
        "session": "s", "project": "web", "kind": "needs_you",
    });
    format!("{event}\n")
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_bottle_reaches_the_other_device_and_opening_it_there_clears_it_here() {
    let world = World::new();
    let (a, b) = (world.device("a"), world.device("b"));
    a.ask("web");
    let said = a.set_up();
    let sent = "Received the logs of 0 other devices, 0 changed. This device's log was sent.\n";
    assert_eq!(said, sent);
    let said = b.set_up();
    assert!(said.starts_with("Received the log of 1 other device, 1 changed."));
    assert!(said.contains("no events to send"), "{said}");
    let name = format!("device-{}", &a.id()[..4]);
    let bottles = b.bottles();
    assert!(
        bottles.contains("web") && bottles.contains(&name),
        "{bottles}"
    );
    assert_eq!(b.events(&a.id()), a.events(&a.id()));

    let answer: Value = serde_json::from_str(&b.ok(&["open"])).unwrap();
    assert_eq!(answer["type"], "opened");
    assert_eq!(answer["jump"], "elsewhere");
    assert!(a.bottles().contains("web"));
    b.ok(&["sync"]);
    a.ok(&["sync"]);
    assert!(!a.bottles().contains("web"));
    assert_eq!(files(&a.home.join("events")).len(), 2);
}

#[test]
fn two_devices_agree_on_the_earlier_buddy_after_a_sync() {
    let world = World::new();
    let (a, b, c) = (world.device("a"), world.device("b"), world.device("c"));
    let buddy = |device: &Device| -> Value {
        let answer: Value = serde_json::from_str(&device.ok(&["status", "--json"])).unwrap();
        answer["buddy"].clone()
    };
    a.ok(&["hatch", "Early", "--species", "pebble"]);
    // The next one hatches later by the clock too.
    thread::sleep(Duration::from_millis(5));
    b.ok(&["hatch", "Late"]);
    let mut early = buddy(&a);
    assert_eq!(buddy(&b)["name"], "Late");

    a.set_up();
    b.set_up();
    a.ok(&["sync"]);
    // The later hatch is on both devices and counts for nothing.
    assert_eq!(a.events(&b.id())[0]["name"], "Late");
    for device in [&a, &b] {
        assert_eq!(buddy(device), early);
    }

    // A device that never hatched one has it too, and hatching there writes nothing.
    c.set_up();
    assert_eq!(buddy(&c), early);
    let said = c.ok(&["hatch", "Third"]);
    assert!(
        said.starts_with("Early the pebble is already here"),
        "{said}"
    );
    assert!(c.log(&c.id()).is_none());

    // The device appears under its new name everywhere, and nothing else changes.
    a.ok(&["device-name", "studio"]);
    a.ok(&["sync"]);
    b.ok(&["sync"]);
    early["hatched_on"] = "studio".into();
    assert_eq!(buddy(&a), early);
    assert_eq!(buddy(&b), early);
}

#[test]
fn a_rename_reaches_every_device_and_the_later_one_counts() {
    let world = World::new();
    let (a, b) = (world.device("a"), world.device("b"));
    let name = |device: &Device| -> Value {
        let answer: Value = serde_json::from_str(&device.ok(&["status", "--json"])).unwrap();
        answer["buddy"]["name"].clone()
    };
    a.ok(&["hatch", "Momo"]);
    a.set_up();
    b.set_up();
    // On two devices before the next sync.
    a.ok(&["rename", "First"]);
    thread::sleep(Duration::from_millis(5));
    b.ok(&["rename", "Second"]);
    for device in [&a, &b, &a] {
        device.ok(&["sync"]);
    }
    assert_eq!((name(&a), name(&b)), ("Second".into(), "Second".into()));
}

#[test]
fn a_hatch_and_a_rename_are_sent_by_themselves() {
    let world = World::new();
    let a = world.device("a");
    a.set_up();
    for (command, name) in [("hatch", "Momo"), ("rename", "Kiki")] {
        a.ok(&[command, name]);
        wait_until("the name arrives", || {
            let branch = a.branch();
            world.branches().contains(&branch)
                && world
                    .on_remote(&["show", &format!("{branch}:events.jsonl")], b"")
                    .contains(name)
        });
    }
}

#[test]
fn what_leaves_has_the_current_name_a_fixed_identity_and_one_file() {
    let world = World::new();
    let a = world.device("a");
    a.ask("web");
    let id = a.id();
    #[cfg(unix)]
    let host = rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned();
    #[cfg(not(unix))]
    let host = "old-host".to_string();
    // A line from before devices had names, with a field of a later version.
    let mut old: Value = serde_json::from_str(&line(&id, "old")).unwrap();
    old["device_label"] = json!(host);
    old["later"] = json!({"kept": true});
    let before = format!("{old}\n{}", a.log(&id).unwrap());
    fs::write(a.log_path(&id), &before).unwrap();
    a.ok(&["device-name", "desk"]);
    a.set_up();
    // The log on the device stays as it was.
    assert_eq!(a.log(&id).unwrap(), before);

    let branch = a.branch();
    assert_eq!(world.branches(), [branch.as_str()]);
    let sent = world.on_remote(&["show", &format!("{branch}:events.jsonl")], b"");
    let sent: Vec<Value> = sent
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|event| event["device_label"] == "desk"));
    assert_eq!(sent[0]["later"], old["later"]);
    let tree = world.on_remote(&["ls-tree", "-r", "--name-only", &branch], b"");
    assert_eq!(tree, "events.jsonl");
    let format = "--format=%an <%ae> %at %cn <%ce> %ct [%P]";
    let commit = world.on_remote(&["log", format, &branch], b"");
    let who = "Buddy <buddy@localhost> 946684800";
    assert_eq!(commit, format!("{who} {who} []"));

    // Every object the remote holds, reachable or not.
    let list = "--batch-check=%(objecttype) %(objectname)";
    let objects = world.on_remote(&["cat-file", "--batch-all-objects", list], b"");
    assert_eq!(objects.lines().count(), 3, "{objects}");
    for object in objects.lines() {
        let (kind, name) = object.split_once(' ').unwrap();
        if kind != "tree" {
            let content = world.on_remote(&["cat-file", kind, name], b"");
            assert!(!content.contains(&host), "{kind} holds the host name");
        }
    }
}

#[test]
fn an_unchanged_log_is_not_pushed_and_a_changed_one_replaces_the_commit() {
    let world = World::new();
    let a = world.device("a");
    a.ask("web");
    a.set_up();
    let commit = || world.on_remote(&["rev-parse", &a.branch()], b"");
    let first = commit();
    // A push would fail now.
    let reference = world.remote().join("refs/heads").join(a.branch());
    let lock = reference.with_extension("lock");
    fs::write(&lock, "").unwrap();
    assert!(a.ok(&["sync"]).contains("log was unchanged"));
    assert_eq!(commit(), first);
    a.ask("api");
    assert!(a.fails(&["sync"]).contains("git push failed"));
    fs::remove_file(&lock).unwrap();
    assert!(a.ok(&["sync"]).contains("log was sent"));
    assert_ne!(commit(), first);
    let count = world.on_remote(&["rev-list", "--count", &a.branch()], b"");
    assert_eq!(count, "1");
    // A branch that disappeared is sent again.
    world.on_remote(
        &["update-ref", "-d", &format!("refs/heads/{}", a.branch())],
        b"",
    );
    assert!(a.ok(&["sync"]).contains("log was sent"));
}

#[test]
fn received_logs_are_checked_and_never_replace_the_own_one() {
    let world = World::new();
    let a = world.device("a");
    a.ask("web");
    a.set_up();
    let (id, own) = (a.id(), a.log(&a.id()));
    let good = line(OTHER, "1");
    let mixed = format!(
        "{good}{}nonsense\n{}",
        line(&id, "2"),
        line(OTHER, "3").trim_end()
    );
    world.plant(&format!("device/{OTHER}"), "events.jsonl", mixed.as_bytes());
    world.plant(&a.branch(), "events.jsonl", line(&id, "forged").as_bytes());
    world.plant("device/not-an-id", "events.jsonl", good.as_bytes());
    world.plant("main", "events.jsonl", good.as_bytes());
    assert!(
        a.ok(&["sync"])
            .starts_with("Received the log of 1 other device, 1 changed.")
    );
    assert_eq!(a.log(&id), own);
    assert_eq!(a.log(OTHER), Some(good.clone()));
    assert_eq!(files(&a.home.join("events")).len(), 2);

    // The device is gone from the remote, its log stays.
    world.on_remote(
        &["update-ref", "-d", &format!("refs/heads/device/{OTHER}")],
        b"",
    );
    assert!(
        a.ok(&["sync"])
            .starts_with("Received the logs of 0 other devices")
    );
    assert_eq!(a.log(OTHER), Some(good));
}

#[test]
fn a_log_that_is_too_large_or_missing_is_refused_without_stopping_the_rest() {
    let world = World::new();
    let a = world.device("a");
    a.ask("web");
    let large = "00000000-0000-4000-8000-00000000000c";
    let missing = "00000000-0000-4000-8000-00000000000d";
    let mut log = line(large, "1").into_bytes();
    log.resize(32 * 1024 * 1024 + 1, b'\n');
    world.plant(&format!("device/{large}"), "events.jsonl", &log);
    world.plant(&format!("device/{missing}"), "other.txt", b"x");
    let good = line(OTHER, "1");
    world.plant(&format!("device/{OTHER}"), "events.jsonl", good.as_bytes());
    let remote = world.remote();
    let output = a.run(&["sync", "git", remote.to_str().unwrap()]);
    assert!(output.status.success());
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!(errors.lines().count(), 2, "{errors}");
    assert!(errors.contains(&format!("{large}: it is too large")));
    assert!(errors.contains(&format!("{missing}: its branch has no events.jsonl")));
    assert_eq!(a.log(OTHER), Some(good));
    assert_eq!(files(&a.home.join("events")).len(), 2);
}

#[test]
fn a_refused_address_writes_nothing() {
    let world = World::new();
    let a = world.device("a");
    for url in [
        "-x",
        "--upload-pack=x",
        "ext::sh -c true",
        "http://t0ken@h/a",
        "",
    ] {
        let errors = a.fails(&["sync", "git", url]);
        assert!(!errors.contains("t0ken"), "{errors}");
        assert!(!a.home.exists(), "{url}");
    }
    a.set_up();
    let setup = fs::read(a.home.join("sync.json")).unwrap();
    a.fails(&["sync", "git", "ext::sh -c true"]);
    assert_eq!(fs::read(a.home.join("sync.json")).unwrap(), setup);
}

#[test]
fn sync_needs_a_transport_and_off_forgets_it() {
    let world = World::new();
    let (a, b) = (world.device("a"), world.device("b"));
    assert!(a.fails(&["sync"]).contains("buddy sync git <URL>"));
    a.ok(&["sync", "off"]);
    assert!(!a.home.exists());

    b.ask("web");
    b.set_up();
    a.set_up();
    let setup = a.home.join("sync.json");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&setup).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    a.ok(&["sync", "off"]);
    assert_eq!(files(&a.home), ["device-id", "events", "sync.lock"]);
    assert_eq!(a.events(&b.id()), b.events(&b.id()));
    assert_eq!(world.branches(), [b.branch()]);
    assert!(a.fails(&["sync"]).contains("buddy sync git <URL>"));

    for damaged in ["{", r#"{"transport":"git","url":"ext::sh -c true"}"#] {
        fs::write(&setup, damaged).unwrap();
        assert!(a.fails(&["sync"]).contains("damaged"));
    }
}

#[test]
fn another_address_forgets_what_the_first_repository_held() {
    let world = World::new();
    let (a, b) = (world.device("a"), world.device("b"));
    b.ask("web");
    b.set_up();
    a.ask("api");
    a.set_up();
    world.repository("second.git");
    // A relative path is remembered for runs that start elsewhere.
    let mut switch = a.command(&["sync", "git", "second.git"]);
    let output = output(switch.current_dir(world.dir.path()));
    assert!(output.status.success());
    let said = String::from_utf8(output.stdout).unwrap();
    assert!(
        said.contains("0 other devices") && said.contains("was sent"),
        "{said}"
    );
    assert!(a.ok(&["sync"]).contains("log was unchanged"));
    let refs = a.home.join("sync/git");
    let args = ["--git-dir", refs.to_str().unwrap(), "for-each-ref"];
    assert!(!world.git(&args, b"").contains(&b.id()));
    assert_eq!(a.events(&b.id()), b.events(&b.id()));
}

#[test]
fn remotes_and_push_settings_of_the_user_send_nothing_elsewhere() {
    let world = World::new();
    let (a, b) = (world.device("a"), world.device("b"));
    let second = world.repository("second.git");
    let second = second.to_str().unwrap();
    // The second repository holds a log that must not arrive.
    let args = ["push", "--quiet", second, "refs/heads/*:refs/heads/*"];
    let good = line(OTHER, "1");
    world.plant(&format!("device/{OTHER}"), "events.jsonl", good.as_bytes());
    world.on_remote(&args, b"");
    world.on_remote(
        &["update-ref", "-d", &format!("refs/heads/device/{OTHER}")],
        b"",
    );
    let refs = || world.git(&["--git-dir", second, "for-each-ref"], b"");
    let before = refs();

    let config = world.dir.path().join("gitconfig");
    let mut text = String::new();
    // Names Buddy could use, and patterns that git does not know.
    for name in ["origin", "buddy", "buddy-", "buddy-*"] {
        text += &format!(
            "[remote \"{name}\"]\nurl = {second}\npushurl = {second}\nvcs = ext\nmirror = true\n\
             fetch = +refs/*:refs/*\npush = +refs/*:refs/*\n"
        );
    }
    text += "[remote]\npushDefault = origin\n";
    text += "[push]\ndefault = matching\nfollowTags = true\ngpgSign = true\npushOption = x\n";
    // Rewriting an address is the user's choice and keeps working.
    let remote = world.remote();
    let target = remote.to_str().unwrap();
    text += &format!("[url \"{target}\"]\ninsteadOf = ssh://events\n");
    // Git reads a backslash as the start of an escape.
    if cfg!(windows) {
        text = text.replace('\\', "/");
    }
    fs::write(&config, text).unwrap();
    let sync = |device: &Device, args: &[&str]| {
        let mut command = device.command(args);
        let output = output(command.env("GIT_CONFIG_GLOBAL", &config));
        let errors = String::from_utf8(output.stderr).unwrap();
        assert!(output.status.success() && errors.is_empty(), "{errors}");
    };
    a.ask("web");
    b.ask("api");
    sync(&a, &["sync", "git", "ssh://events"]);
    sync(&b, &["sync", "git", remote.to_str().unwrap()]);
    sync(&a, &["sync"]);
    let mut branches = [a.branch(), b.branch()];
    branches.sort();
    assert_eq!(world.branches(), branches);
    assert_eq!(a.events(&b.id()), b.events(&b.id()));
    assert_eq!(b.events(&a.id()), a.events(&a.id()));
    assert_eq!((a.log(OTHER), b.log(OTHER)), (None, None));
    assert_eq!(refs(), before);
    // Not even an object without a branch.
    let count = ["--git-dir", second, "count-objects", "-v"];
    let objects = world.git(&count, b"");
    assert!(
        objects.contains("count: 3") || objects.contains("in-pack: 3"),
        "{objects}"
    );
}

/// A web server on this machine that lets nobody in. Returns its address and the logins it is sent.
#[cfg(unix)]
fn closed_server() -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/", listener.local_addr().unwrap());
    let (sender, logins) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let lines = BufReader::new(stream.try_clone().unwrap()).lines();
            for line in lines
                .map_while(Result::ok)
                .take_while(|line| !line.is_empty())
            {
                if let Some(login) = line.strip_prefix("Authorization: ") {
                    let _ = sender.send(login.into());
                }
            }
            let answer = "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\n\
                          Content-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    (address, logins)
}

#[cfg(unix)]
fn script(path: &Path, text: &str) {
    write_script(path, &format!("#!/bin/sh\n{text}\n"));
}

#[cfg(unix)]
#[test]
fn git_opens_no_window_for_a_password_but_uses_credential_helpers() {
    let world = World::new();
    let a = world.device("a");
    let (address, logins) = closed_server();
    let path = |name: &str| world.dir.path().join(name);
    let (ask, marker, config) = (path("ask"), path("asked"), path("gitconfig"));
    script(
        &ask,
        &format!("echo asked >> '{}'\necho secret", marker.display()),
    );
    // Buddy refuses http, and a rewrite by the user's own settings leads there.
    let rewrite = format!("[url \"{address}\"]\ninsteadOf = ssh://events/\n");
    let core = format!("[core]\naskPass = {}\n", ask.display());
    let isolate = |command: &mut Command, variable: Option<&str>| {
        for name in ["GIT_ASKPASS", "SSH_ASKPASS"] {
            command.env_remove(name);
        }
        if let Some(name) = variable {
            command.env(name, &ask);
        }
        command
            .env("GIT_CONFIG_GLOBAL", &config)
            .env("no_proxy", "127.0.0.1");
    };
    for (variable, setting) in [
        (Some("GIT_ASKPASS"), ""),
        (Some("SSH_ASKPASS"), ""),
        (None, core.as_str()),
    ] {
        fs::write(&config, format!("{rewrite}{setting}")).unwrap();
        // Git alone would run the program, so this setup does make it ask.
        let mut git = world.isolated("git");
        isolate(&mut git, variable);
        git.args(["ls-remote", "ssh://events/a"])
            .env("GIT_TERMINAL_PROMPT", "0");
        assert!(!output(&mut git).status.success());
        assert!(marker.exists(), "{variable:?}: git did not ask");
        fs::remove_file(&marker).unwrap();
        while logins.try_recv().is_ok() {}

        let mut sync = a.command(&["sync", "git", "ssh://events/a"]);
        isolate(&mut sync, variable);
        let errors = failure(output(&mut sync));
        assert!(errors.contains("could not read Username"), "{errors}");
        assert!(!marker.exists(), "{variable:?}: a program was asked");
        assert!(logins.try_recv().is_err());
    }
    script(
        &path("helper"),
        "test \"$1\" = get && echo username=me && echo password=pw",
    );
    let helper = format!("[credential]\nhelper = {}\n", path("helper").display());
    fs::write(&config, format!("{rewrite}{core}{helper}")).unwrap();
    let mut sync = a.command(&["sync"]);
    isolate(&mut sync, Some("GIT_ASKPASS"));
    failure(output(&mut sync));
    assert!(!marker.exists());
    // `me:pw`
    assert_eq!(logins.try_recv().unwrap(), "Basic bWU6cHc=");
}

#[cfg(unix)]
#[test]
fn the_ssh_command_of_the_user_runs_and_is_told_to_open_no_window() {
    let world = World::new();
    let a = world.device("a");
    let (ssh, seen) = (world.dir.path().join("ssh"), world.dir.path().join("seen"));
    script(
        &ssh,
        &format!(
            "echo \"$SSH_ASKPASS_REQUIRE $*\" >> '{}'\nexit 1",
            seen.display()
        ),
    );
    let mut sync = a.command(&["sync", "git", "git@events.invalid:a.git"]);
    failure(output(sync.env("GIT_SSH_COMMAND", &ssh)));
    let seen = fs::read_to_string(seen).unwrap();
    assert!(
        seen.starts_with("never ") && seen.contains("git@events.invalid"),
        "{seen}"
    );
}

#[cfg(unix)]
#[test]
fn a_login_from_the_environment_of_one_session_is_not_used() {
    let world = World::new();
    let a = world.device("a");
    let (ssh, seen) = (world.dir.path().join("ssh"), world.dir.path().join("seen"));
    // What git starts sees what a credential helper would see.
    let names = [
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "GH_ENTERPRISE_TOKEN",
        "GITHUB_ENTERPRISE_TOKEN",
    ];
    let shown: Vec<String> = names
        .iter()
        .map(|name| format!("${{{name}:-none}}"))
        .collect();
    script(
        &ssh,
        &format!(
            "echo \"{}\" >> '{}'\nexit 1",
            shown.join(" "),
            seen.display()
        ),
    );
    let mut sync = a.command(&["sync", "git", "git@events.invalid:a.git"]);
    sync.env("GIT_SSH_COMMAND", &ssh);
    for name in names {
        sync.env(name, "of-another-account");
    }
    failure(output(&mut sync));
    let seen = fs::read_to_string(seen).unwrap();
    assert!(seen.starts_with("none none none none\n"), "{seen}");
}

#[cfg(unix)]
#[test]
fn a_signal_ends_the_sync_and_what_git_started() {
    use rustix::process::{Pid, Signal, kill_process, test_kill_process};
    let world = World::new();
    let a = world.device("a");
    let (ssh, seen) = (world.dir.path().join("ssh"), world.dir.path().join("seen"));
    // Git passes SIGTERM on, which does not help with a program that ignores it.
    script(
        &ssh,
        &format!(
            "trap '' TERM\necho $$ > '{}'\nexec /bin/sleep 60",
            seen.display()
        ),
    );
    for signal in [Signal::TERM, Signal::INT, Signal::HUP] {
        let mut sync = a.command(&["sync", "git", "git@events.invalid:a.git"]);
        let child = spawn(sync.env("GIT_SSH_COMMAND", &ssh));
        let start = Instant::now();
        let id = loop {
            let id = fs::read_to_string(&seen).unwrap_or_default();
            if id.ends_with('\n') {
                break Pid::from_raw(id.trim().parse().unwrap()).unwrap();
            }
            assert!(start.elapsed() < Duration::from_secs(20), "ssh never ran");
            thread::sleep(Duration::from_millis(5));
        };
        kill_process(Pid::from_child(&child), signal).unwrap();
        let errors = failure(child.wait_with_output().unwrap());
        assert!(errors.contains("stopped by a signal"), "{errors}");
        assert!(start.elapsed() < Duration::from_secs(20));
        // In a terminal, what git started is not Buddy's to end.
        if fs::File::open("/dev/tty").is_err() {
            assert!(test_kill_process(id).is_err(), "{signal:?}: ssh still runs");
        }
        fs::remove_file(&seen).unwrap();
        a.ok(&["sync", "off"]);
    }
}

#[test]
fn failures_are_one_line_and_cost_nothing() {
    let world = World::new();
    let a = world.device("a");
    a.ask("web");
    let own = a.log(&a.id());
    let nowhere = world.dir.path().join("nowhere.git");
    let errors = a.fails(&["sync", "git", nowhere.to_str().unwrap()]);
    assert!(errors.contains("git fetch failed"), "{errors}");
    // It is remembered, so the next run tries again.
    assert!(a.fails(&["sync"]).contains("git fetch failed"));
    world.repository("nowhere.git");
    assert!(a.ok(&["sync"]).contains("log was sent"));

    let mut without_git = a.command(&["sync"]);
    without_git.env("PATH", world.dir.path().join("person"));
    let errors = failure(output(&mut without_git));
    assert!(errors.contains("git was not found"), "{errors}");
    assert_eq!(a.log(&a.id()), own);
}

#[test]
fn a_second_run_does_not_mix_with_the_first() {
    let world = World::new();
    let a = world.device("a");
    a.ask("web");
    a.set_up();
    let lock = fs::File::create(a.home.join("sync.lock")).unwrap();
    lock.lock().unwrap();
    for args in [&["sync"][..], &["sync", "off"]] {
        assert!(a.fails(args).contains("another `buddy sync` is running"));
    }
    // One that is about to end is waited for.
    thread::scope(|scope| {
        scope.spawn(|| a.ok(&["sync"]));
        thread::sleep(Duration::from_millis(500));
        drop(lock);
    });
    a.ok(&["sync"]);
}

#[test]
fn the_settings_of_a_surrounding_git_command_do_not_matter() {
    let world = World::new();
    let a = world.device("a");
    a.ask("web");
    a.set_up();
    // As in a hook of another repository, by a person with a name of their own.
    let other = world.repository("other.git");
    a.ask("api");
    let mut sync = a.command(&["sync"]);
    sync.env("GIT_DIR", &other)
        .env("GIT_OBJECT_DIRECTORY", other.join("objects"))
        .env("GIT_AUTHOR_NAME", "Someone Real")
        .env("GIT_COMMITTER_EMAIL", "someone@example.com");
    let output = output(&mut sync);
    assert!(output.status.success());
    let format = "--format=%an %ae %cn %ce";
    let who = world.on_remote(&["log", format, &a.branch()], b"");
    assert_eq!(who, "Buddy buddy@localhost Buddy buddy@localhost");
}

/// Git as the devices in these tests find it. It notes each fetch, holds it while the file `hold`
/// exists, and notes when two commands run at once.
#[cfg(unix)]
struct Git {
    dir: PathBuf,
}

#[cfg(unix)]
impl Git {
    fn new(world: &World) -> Self {
        let dir = world.dir.path().to_path_buf();
        fs::create_dir(dir.join("bin")).unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let real = std::env::split_paths(&path).map(|dir| dir.join("git"));
        let real = real.into_iter().find(|git| git.is_file()).unwrap();
        let text = format!(
            "dir='{}'\n\
             mkdir \"$dir/busy\" || echo x >> \"$dir/overlaps\"\n\
             case \" $* \" in *' fetch '*)\n\
             echo x >> \"$dir/fetches\"\n\
             while [ -e \"$dir/hold\" ]; do /bin/sleep 0.02; done;;\n\
             esac\n\
             '{}' \"$@\"\nstatus=$?\n/bin/rmdir \"$dir/busy\"\nexit $status",
            dir.display(),
            real.display()
        );
        script(&dir.join("bin/git"), &text);
        Self { dir }
    }

    /// A device that uses this git. Only one may, or two devices would count as an overlap.
    fn device<'a>(&self, world: &'a World, name: &str) -> Device<'a> {
        let mut device = world.device(name);
        let old = device.path.clone();
        let paths = [self.dir.join("bin")]
            .into_iter()
            .chain(std::env::split_paths(&old));
        device.path = std::env::join_paths(paths).unwrap();
        device
    }

    fn hold(&self) {
        fs::write(self.dir.join("hold"), "").unwrap();
    }

    fn let_go(&self) {
        fs::remove_file(self.dir.join("hold")).unwrap();
    }

    fn fetches(&self) -> usize {
        fs::read(self.dir.join("fetches")).map_or(0, |text| text.len() / 2)
    }

    fn overlapped(&self) -> bool {
        self.dir.join("overlaps").exists()
    }
}

impl World {
    /// Whether the remote holds an event of this session, or one that opened a bottle.
    fn holds(&self, device: &Device, text: &str) -> bool {
        self.branches().contains(&device.branch())
            && self
                .on_remote(&["show", &format!("{}:events.jsonl", device.branch())], b"")
                .contains(text)
    }
}

impl Device<'_> {
    /// Waits until everything that was asked for is done.
    fn settle(&self) {
        wait_until("a quiet background", || {
            !self.home.join("sync.wanted").exists() && !is_syncing(&self.home)
        });
    }

    fn record(&self) -> Value {
        let text = fs::read(self.home.join("sync-status.json")).unwrap();
        serde_json::from_slice(&text).unwrap()
    }

    /// Makes it look as if this many attempts had failed, the last one now.
    #[cfg(unix)]
    fn pretend_failures(&self, count: u64) {
        let mut record = self.record();
        record["failures"] = json!(count);
        let draft = self.home.join("pretended");
        fs::write(&draft, record.to_string()).unwrap();
        fs::rename(&draft, self.home.join("sync-status.json")).unwrap();
    }

    /// Makes the last attempt look this much older. This stands in for the time that passes, so that
    /// Buddy needs no setting for its intervals.
    #[cfg(unix)]
    fn age(&self, seconds: u64) {
        let mut record = self.record();
        record["attempt"] = json!(record["attempt"].as_u64().unwrap() - seconds * 1000);
        let draft = self.home.join("aged");
        fs::write(&draft, record.to_string()).unwrap();
        fs::rename(&draft, self.home.join("sync-status.json")).unwrap();
    }
}

#[test]
fn an_event_is_sent_by_itself_and_so_is_the_next_one() {
    let world = World::new();
    let a = world.device("a");
    a.set_up();
    for session in ["web", "api"] {
        a.hook(session);
        wait_until(session, || world.holds(&a, session));
    }
    a.settle();
    assert!(a.ok(&["sync"]).contains("log was unchanged"));
}

#[test]
fn a_hook_ends_at_once_while_a_remote_says_nothing() {
    let world = World::new();
    let a = world.device("a");
    a.hook("before");
    // Takes connections, and git waits for the first word. It gives up once this is dropped.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}/events.git", silent.local_addr().unwrap());
    let setup = json!({"transport": "git", "url": url});
    fs::write(a.home.join("sync.json"), setup.to_string()).unwrap();
    let start = Instant::now();
    let file = a.home.join("sync.json");
    let _give_up = thread::spawn(move || {
        thread::sleep(Duration::from_secs(8));
        // Without a setup, nothing tries again.
        let _ = fs::remove_file(file);
        drop(silent);
    });
    // Returns once both pipes of the hook are closed, also by whatever it started.
    a.hook("web");
    let took = start.elapsed();
    wait_until("a sync", || is_syncing(&a.home));
    assert!(took < Duration::from_secs(3), "{took:?}");
}

#[cfg(unix)]
#[test]
fn a_hook_waits_neither_for_git_nor_with_its_pipes() {
    let world = World::new();
    let git = Git::new(&world);
    let a = git.device(&world, "a");
    a.set_up();
    git.hold();
    let before = git.fetches();
    let start = Instant::now();
    a.hook("web");
    let took = start.elapsed();
    wait_until("a fetch", || git.fetches() > before);
    // Another one while the first still runs.
    let start = Instant::now();
    a.hook("api");
    let took = took.max(start.elapsed());
    assert!(took < Duration::from_secs(3), "{took:?}");
    assert!(is_syncing(&a.home));
    git.let_go();
    wait_until("both events", || world.holds(&a, "api"));
    assert!(world.holds(&a, "web"));
}

#[cfg(unix)]
#[test]
fn requests_during_a_sync_make_exactly_one_more_follow() {
    let world = World::new();
    let git = Git::new(&world);
    let a = git.device(&world, "a");
    a.set_up();
    git.hold();
    let before = git.fetches();
    a.hook("first");
    wait_until("the first fetch", || git.fetches() == before + 1);
    let sessions = ["one", "two", "three", "four"];
    thread::scope(|scope| {
        for session in sessions {
            let a = &a;
            scope.spawn(move || a.hook(session));
        }
    });
    assert_eq!(git.fetches(), before + 1);
    git.let_go();
    a.settle();
    assert_eq!(git.fetches(), before + 2);
    assert!(!git.overlapped());
    assert!(sessions.iter().all(|session| world.holds(&a, session)));
}

/// What `buddy frames` says about the bottles, for as long as this lives.
#[cfg(unix)]
struct Stream {
    child: Child,
    states: Receiver<String>,
}

#[cfg(unix)]
impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(unix)]
impl Stream {
    fn start(device: &Device) -> Self {
        let mut child = spawn(&mut device.command(&["frames"]));
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let (sender, states) = channel();
        thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                if line.contains(r#""type":"state""#) && sender.send(line).is_err() {
                    return;
                }
            }
        });
        Self { child, states }
    }

    fn wait_for(&self, what: &str, wanted: impl Fn(&str) -> bool) {
        let start = Instant::now();
        while let Some(left) = LIMIT.checked_sub(start.elapsed()) {
            match self.states.recv_timeout(left) {
                Ok(state) if wanted(&state) => return,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        panic!("the stream never showed {what}");
    }
}

#[cfg(unix)]
#[test]
fn views_receive_by_themselves_and_an_opened_bottle_disappears_elsewhere() {
    let world = World::new();
    let git = Git::new(&world);
    let (a, b) = (git.device(&world, "a"), world.device("b"));
    a.set_up();
    b.set_up();
    let before = git.fetches();
    // As many as there are Claude Code sessions.
    let streams = [(); 4].map(|()| Stream::start(&a));
    for stream in &streams {
        stream.wait_for("the beach", |state| !state.contains("web"));
    }
    b.hook("web");
    wait_until("the event", || world.holds(&b, "web"));
    // The last sync is recent, so nobody asked for another one.
    assert_eq!(git.fetches(), before);
    a.age(30);
    for stream in &streams {
        stream.wait_for("the bottle", |state| state.contains("web"));
    }
    a.settle();
    assert_eq!(git.fetches(), before + 1);

    let stream = Stream::start(&b);
    stream.wait_for("the bottle", |state| state.contains("web"));
    a.ok(&["open"]);
    wait_until("the opened bottle", || world.holds(&a, "opened"));
    b.settle();
    b.age(30);
    stream.wait_for("an empty beach", |state| !state.contains("· web ·"));
    b.settle();
    assert!(!git.overlapped());
}

#[cfg(unix)]
#[test]
fn without_a_setup_nothing_starts_and_nothing_is_written() {
    let world = World::new();
    let git = Git::new(&world);
    let a = git.device(&world, "a");
    let said = a.run(&["sync", "status"]);
    assert_eq!(said.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&said.stdout).contains("not set up"));
    assert!(!a.home.exists());
    a.hook("web");
    let stream = Stream::start(&a);
    stream.wait_for("the bottle", |state| state.contains("web"));
    a.ok(&["open"]);
    stream.wait_for("an empty beach", |state| !state.contains("· web ·"));
    a.ok(&["sync", "background"]);
    assert_eq!(files(&a.home), ["device-id", "events"]);
    assert!(!git.dir.join("fetches").exists());
}

#[cfg(unix)]
#[test]
fn failures_are_told_by_the_status_and_make_attempts_rare() {
    let world = World::new();
    let git = Git::new(&world);
    let a = git.device(&world, "a");
    a.set_up();
    let said = a.ok(&["sync", "status"]);
    let remote = world.remote();
    let expected = format!(
        "Sync is set up with {}.\nIt last worked just now.\n",
        remote.display()
    );
    assert_eq!(said, expected);

    let away = world.dir.path().join("away.git");
    fs::rename(&remote, &away).unwrap();
    let before = git.fetches();
    let failures = |count| {
        wait_until("a failure", || a.record()["failures"] == count);
        assert_eq!(git.fetches() as u64, before as u64 + count);
    };
    a.hook("web");
    failures(1);
    let said = a.run(&["sync", "status"]);
    assert_eq!(said.status.code(), Some(1));
    let said = String::from_utf8(said.stdout).unwrap();
    assert!(said.contains("It last worked just now."), "{said}");
    let failed = "The latest attempt failed just now: git fetch failed: ";
    assert!(said.contains(failed), "{said}");

    // The next event does not make git start. The one that waits goes on when the time has come.
    a.hook("api");
    thread::sleep(Duration::from_secs(1));
    failures(1);
    a.age(30);
    failures(2);
    a.age(30);
    thread::sleep(Duration::from_secs(1));
    failures(2);
    a.age(30);
    failures(3);
    // From the longest pause on nobody waits, and yet the request is kept.
    let mut record = a.record();
    record["failures"] = json!(6);
    fs::write(a.home.join("sync-status.json"), record.to_string()).unwrap();
    wait_until("the end of the process", || !is_syncing(&a.home));
    a.hook("docs");
    assert!(a.home.join("sync.wanted").exists());

    // The user does not have to wait, and starts over also when it fails again.
    assert!(a.fails(&["sync"]).contains("git fetch failed"));
    assert_eq!(a.record()["failures"], 1);
    fs::rename(&away, &remote).unwrap();
    assert!(a.ok(&["sync"]).contains("log was sent"));
    assert_eq!(a.ok(&["sync", "status"]), expected);
    a.settle();
    a.hook("last");
    wait_until("the next event", || world.holds(&a, "last"));
    assert!(!git.overlapped());
}

#[test]
fn the_status_never_shows_or_keeps_a_login() {
    let world = World::new();
    let a = world.device("a");
    a.ask("web");
    // Nothing listens on this port of this machine.
    let url = "https://me:t0ken@127.0.0.1:1/x.git";
    a.fails(&["sync", "git", url]);
    let said = String::from_utf8(a.run(&["sync", "status"]).stdout).unwrap();
    assert!(said.starts_with("Sync is set up with https://127.0.0.1:1/x.git.\n"));
    assert!(said.contains("It has not worked yet."), "{said}");
    let record = a.record().to_string();
    assert!(!said.contains("t0ken") && !record.contains("t0ken"));
    a.ok(&["sync", "off"]);
    assert_eq!(files(&a.home), ["device-id", "events", "sync.lock"]);
}

#[cfg(unix)]
#[test]
fn a_request_that_a_failed_sync_by_hand_took_is_tried_again() {
    let world = World::new();
    let git = Git::new(&world);
    let a = git.device(&world, "a");
    a.set_up();
    // A pause that is long enough for all that follows.
    a.pretend_failures(1);
    a.hook("web");
    wait_until("a process that waits", || is_syncing(&a.home));
    git.hold();
    let before = git.fetches();
    let by_hand = spawn(&mut a.command(&["sync"]));
    wait_until("the sync by hand", || git.fetches() > before);
    // It took the request, so nothing is left to wait for.
    wait_until("the end of the process", || !is_syncing(&a.home));
    let (remote, away) = (world.remote(), world.dir.path().join("away.git"));
    fs::rename(&remote, &away).unwrap();
    git.let_go();
    assert!(failure(by_hand.wait_with_output().unwrap()).contains("git fetch failed"));
    fs::rename(&away, &remote).unwrap();
    wait_until("another process that waits", || is_syncing(&a.home));
    assert!(!world.holds(&a, "web"));
    a.age(30);
    wait_until("the event", || world.holds(&a, "web"));
    a.settle();
}

#[cfg(unix)]
#[test]
fn an_interrupted_sync_by_hand_does_not_hide_the_last_failure() {
    use rustix::process::{Pid, Signal, kill_process};
    let world = World::new();
    let git = Git::new(&world);
    let a = git.device(&world, "a");
    a.set_up();
    let (remote, away) = (world.remote(), world.dir.path().join("away.git"));
    fs::rename(&remote, &away).unwrap();
    a.fails(&["sync"]);
    a.pretend_failures(3);
    let failed = a.record();
    git.hold();
    let before = git.fetches();
    let by_hand = spawn(&mut a.command(&["sync"]));
    wait_until("the sync by hand", || git.fetches() > before);
    let shows_failure = || {
        let output = a.run(&["sync", "status"]);
        assert_eq!(output.status.code(), Some(1));
        let said = String::from_utf8(output.stdout).unwrap();
        assert!(said.contains("git fetch failed: "), "{said}");
        for key in ["failures", "failed", "error", "success"] {
            assert_eq!(a.record()[key], failed[key], "{key}");
        }
    };
    // Neither while it runs nor after it was stopped.
    shows_failure();
    kill_process(Pid::from_child(&by_hand), Signal::INT).unwrap();
    assert!(failure(by_hand.wait_with_output().unwrap()).contains("stopped by a signal"));
    shows_failure();

    git.let_go();
    fs::rename(&away, &remote).unwrap();
    a.ok(&["sync"]);
    assert!(!a.ok(&["sync", "status"]).contains("failed"));
}
