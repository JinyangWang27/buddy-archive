//! The git transport: a repository in which every device has one branch with one commit.
//!
//! Each device replaces only its own branch, so pushes never conflict and the history does not grow.
//! Everything happens in a bare repository of Buddy's own. No work tree, no hooks and no shell.

use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{self, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::store::new_id;
use crate::sync::{LARGEST_LOG, Transport};

/// How long a command may take that only touches this device's disk.
const LOCAL: Duration = Duration::from_secs(30);
/// How long a command may take that talks to the remote.
const NETWORK: Duration = Duration::from_secs(120);
/// How long killed processes may take to vanish. Usually milliseconds, and longer on a busy machine.
#[cfg(unix)]
const VANISH: Duration = Duration::from_secs(5);
/// Longest answer of a command that prints no log.
const ANSWER: u64 = 1024 * 1024;
/// How much of what a failed command says is kept.
const COMPLAINT: usize = 64 * 1024;
/// Longest part of it that is shown, in characters.
const SHOWN: usize = 300;

const FILE: &str = "events.jsonl";
const BRANCHES: &str = "refs/heads/device/";
const FETCHED: &str = "refs/remotes/origin/device/";
/// The commit is the same for the same log, and says nothing about the user or the machine.
const NAME: &str = "Buddy";
const EMAIL: &str = "buddy@localhost";
const DATE: &str = "@946684800 +0000";
/// Carries the address, which may hold a token, so that it is no argument and in no second file.
const ADDRESS: &str = "BUDDY_SYNC_URL";
/// Set while git runs a hook or an alias. They would lead to the repository of that one.
const FOREIGN: [&str; 10] = [
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_SHALLOW_FILE",
    "GIT_WORK_TREE",
];

/// Logins that belong to one terminal or one agent session, not to the device. A credential helper
/// such as the one of `gh` prefers them, and a sync started from that session would then sign in as
/// someone who may not see the repository.
const OF_A_SESSION: [&str; 4] = [
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "GH_ENTERPRISE_TOKEN",
    "GITHUB_ENTERPRISE_TOKEN",
];

/// The address of a repository as it can be remembered, or why it is refused.
pub fn parse_url(text: &str) -> Result<String, &'static str> {
    if text.is_empty() {
        return Err("the address is empty");
    }
    if text.starts_with('-') {
        return Err("the address must not start with `-`");
    }
    if text.contains(char::is_control) {
        return Err("control characters are not allowed in the address");
    }
    // Git runs a program named after what comes before the two colons.
    let is_scheme = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    if text.trim_start_matches(is_scheme).starts_with("::") {
        return Err("addresses for remote helpers (`name::address`) are not allowed");
    }
    if let Some((scheme, _)) = text.split_once("://") {
        return if ["https", "ssh", "file"].contains(&scheme) {
            Ok(text.into())
        } else {
            Err("expected https://, ssh://, file://, user@host:path or a local path")
        };
    }
    // Like git, take a colon before the first slash for the end of a host name.
    if text.split('/').next().is_some_and(|s| s.contains(':')) {
        return Ok(text.into());
    }
    // The next run may start in another directory.
    path::absolute(text)
        .ok()
        .and_then(|path| path.to_str().map(Into::into))
        .ok_or("the local path cannot be resolved")
}

/// An address without its login, to show it. Rather too short than with a part of a token.
pub fn without_login(url: &str) -> String {
    let after_login = |text: &str| text.rfind('@').map_or(0, |at| at + 1);
    if let Some((scheme, rest)) = url.split_once("://") {
        return format!("{scheme}://{}", &rest[after_login(rest)..]);
    }
    let host = url.split('/').next().unwrap_or_default();
    if host.contains(':') {
        return url[after_login(host)..].into();
    }
    url.into()
}

pub struct Git {
    folder: PathBuf,
    url: String,
    /// A new name every time. Settings of the user for a remote, such as a second address to push to,
    /// can then never apply to this one.
    remote: String,
    /// Whether commands run apart from Buddy, so that all they started can be ended with them.
    is_apart: bool,
    cancelled: Arc<AtomicBool>,
}

impl Git {
    /// Prepares the local repository. `url` was returned by `parse_url`. Once `cancelled` is set, the
    /// command that runs is ended and no other one starts.
    pub fn open(folder: PathBuf, url: String, cancelled: Arc<AtomicBool>) -> io::Result<Self> {
        fs::create_dir_all(&folder)?;
        let remote = format!("buddy-{}", new_id());
        let git = Self {
            folder,
            url,
            remote,
            is_apart: !has_terminal(),
            cancelled,
        };
        // Harmless if it exists, and it completes one that was interrupted.
        let init = ["init", "--quiet", "--bare", "--template="];
        git.local(&[&init[..], &["--object-format=sha1"]].concat(), b"")?;
        Ok(git)
    }

    fn command(&self) -> Command {
        let mut command = Command::new("git");
        for name in FOREIGN.iter().chain(&OF_A_SESSION) {
            command.env_remove(name);
        }
        command
            .current_dir(&self.folder)
            .arg("--git-dir=.")
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["-c", "protocol.ext.allow=never"])
            .args(["-c", "i18n.commitEncoding=UTF-8"])
            // The user's options for pushes are not meant for this one.
            .args(["-c", "push.pushOption="])
            .arg(format!("--config-env=remote.{}.url={ADDRESS}", self.remote))
            .env(ADDRESS, &self.url)
            // Nobody may be there to answer. Set but empty, the second one also keeps git from the programs
            // in `core.askPass` and `SSH_ASKPASS`. Credential helpers still run.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            // The same for ssh, which may still ask in a terminal.
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env("GIT_AUTHOR_NAME", NAME)
            .env("GIT_AUTHOR_EMAIL", EMAIL)
            .env("GIT_AUTHOR_DATE", DATE)
            .env("GIT_COMMITTER_NAME", NAME)
            .env("GIT_COMMITTER_EMAIL", EMAIL)
            .env("GIT_COMMITTER_DATE", DATE);
        command
    }

    fn run(&self, args: &[&str], input: &[u8], limits: (Duration, u64)) -> io::Result<Vec<u8>> {
        let mut command = self.command();
        command.args(args);
        let (patience, _) = limits;
        run(command, input, limits, self.is_apart, &self.cancelled).map_err(|e| {
            let text = match e.kind() {
                ErrorKind::NotFound => "git was not found, install it first".into(),
                ErrorKind::TimedOut => {
                    let seconds = patience.as_secs();
                    format!("git {} was given up after {seconds} seconds", args[0])
                }
                ErrorKind::Interrupted => "stopped by a signal".into(),
                _ => format!("git {} failed: {e}", args[0]),
            };
            io::Error::new(e.kind(), text)
        })
    }

    fn local(&self, args: &[&str], input: &[u8]) -> io::Result<String> {
        let answer = self.run(args, input, (LOCAL, ANSWER))?;
        Ok(String::from_utf8_lossy(&answer).trim_end().into())
    }
}

impl Transport for Git {
    fn devices(&mut self) -> io::Result<Vec<String>> {
        let branches = format!("+{BRANCHES}*:{FETCHED}*");
        let fetch = [
            "fetch",
            "--quiet",
            "--prune",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            &self.remote,
            &branches,
        ];
        self.run(&fetch, b"", (NETWORK, ANSWER))?;
        let refs = self.local(&["for-each-ref", "--format=%(refname)", FETCHED], b"")?;
        let device = |name: &str| name.strip_prefix(FETCHED).map(Into::into);
        Ok(refs.lines().filter_map(device).collect())
    }

    fn receive(&mut self, device: &str) -> Result<Vec<u8>, String> {
        let file = format!("{FETCHED}{device}:{FILE}");
        // The size is known before anything is read.
        let size = self
            .local(&["cat-file", "-s", &file], b"")
            .map_err(|_| format!("its branch has no {FILE}"))?;
        if size.parse().map_or(true, |size: u64| size > LARGEST_LOG) {
            return Err("it is too large".into());
        }
        let limits = (LOCAL, LARGEST_LOG);
        self.run(&["cat-file", "blob", &file], b"", limits)
            .map_err(|e| e.to_string())
    }

    fn send(&mut self, device: &str, log: &[u8]) -> io::Result<bool> {
        let blob = self.local(&["hash-object", "-w", "--stdin"], log)?;
        let entry = format!("100644 blob {blob}\t{FILE}\n");
        let tree = self.local(&["mktree"], entry.as_bytes())?;
        let commit = ["commit-tree", "--no-gpg-sign", "-m", "Buddy events", &tree];
        let commit = self.local(&commit, b"")?;
        // What the remote held when `devices` looked.
        let fetched = format!("{FETCHED}{device}");
        let current = ["for-each-ref", "--format=%(objectname)", &fetched];
        if self.local(&current, b"")? == commit {
            return Ok(false);
        }
        let branch = format!("{commit}:{BRANCHES}{device}");
        let push = [
            "push",
            "--quiet",
            "--force",
            "--no-follow-tags",
            // A signature would carry the user's identity.
            "--no-signed",
            &self.remote,
            &branch,
        ];
        self.run(&push, b"", (NETWORK, ANSWER))?;
        Ok(true)
    }
}

/// Returns what a successful command printed. The error of one that failed is what it said about it.
fn run(
    mut command: Command,
    input: &[u8],
    (patience, longest): (Duration, u64),
    is_apart: bool,
    cancelled: &AtomicBool,
) -> io::Result<Vec<u8>> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(ErrorKind::Interrupted.into());
    }
    #[cfg(unix)]
    if is_apart {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    let deadline = Instant::now() + patience;
    let stdin = if input.is_empty() {
        Stdio::null()
    } else {
        Stdio::piped()
    };
    let mut child = command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let result = talk(&mut child, input.to_vec(), deadline, longest, cancelled);
    if result.is_ok() {
        child.wait()?;
    } else {
        stop(&mut child, is_apart);
    }
    result
}

/// Leaves an ended child for the caller to collect.
fn talk(
    child: &mut Child,
    input: Vec<u8>,
    deadline: Instant,
    longest: u64,
    cancelled: &AtomicBool,
) -> io::Result<Vec<u8>> {
    // A full pipe would stop the command, so all of them are served at once.
    if let Some(mut stdin) = child.stdin.take() {
        thread::Builder::new().spawn(move || {
            // If the command does not want it all, its status says so.
            let _ = stdin.write_all(&input);
        })?;
    }
    let stdout = child.stdout.take();
    let reader = thread::Builder::new().spawn(move || {
        let mut output = Vec::new();
        if let Some(stdout) = stdout {
            stdout.take(longest).read_to_end(&mut output)?;
        }
        io::Result::Ok(output)
    })?;
    let complaint = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&complaint);
    let stderr = child.stderr.take();
    let listener = thread::Builder::new().spawn(move || {
        let mut part = [0; 4096];
        let Some(mut stderr) = stderr else { return };
        // Ends with the pipe: a read of nothing does not match.
        while let Ok(length @ 1..) = stderr.read(&mut part) {
            let mut heard = heard.lock().unwrap_or_else(PoisonError::into_inner);
            let room = COMPLAINT - heard.len();
            heard.extend_from_slice(&part[..length.min(room)]);
        }
    })?;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Err(ErrorKind::Interrupted.into());
        }
        match end_of(child)? {
            Some(Err(status)) => {
                // A shared ssh connection may keep stderr open for long, so do not wait for its end.
                let moment = Instant::now() + Duration::from_millis(200);
                while !listener.is_finished() && Instant::now() < moment {
                    thread::sleep(Duration::from_millis(2));
                }
                let heard = complaint.lock().unwrap_or_else(PoisonError::into_inner);
                let is_complete = listener.is_finished() && heard.len() < COMPLAINT;
                let reason = reason(&String::from_utf8_lossy(&heard), is_complete);
                return Err(io::Error::other(reason.unwrap_or(status)));
            }
            Some(Ok(())) if reader.is_finished() => {
                return reader
                    .join()
                    .unwrap_or_else(|_| Err(io::Error::other("its output was lost")));
            }
            _ if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
            _ => return Err(ErrorKind::TimedOut.into()),
        }
    }
}

/// The first line that explains a failure, safe to print. Parts of it may come from the remote.
/// If the end is missing, the last line may stop within a login and does not count.
fn reason(complaint: &str, is_complete: bool) -> Option<String> {
    let end = if is_complete {
        complaint.len()
    } else {
        complaint.rfind('\n').unwrap_or(0)
    };
    // Before anything is shortened, or a part of a login could stay.
    let complaint = without_logins(&complaint[..end]);
    let noise = ["warning:", "hint:", "remote:", "to "];
    let line = complaint.lines().map(str::trim).find(|line| {
        let start = line.to_lowercase();
        !line.is_empty() && !noise.iter().any(|noise| start.starts_with(noise))
    })?;
    let line = line.strip_prefix("fatal: ").unwrap_or(line);
    let clean = |c: char| if c.is_control() { '?' } else { c };
    Some(line.chars().take(SHOWN).map(clean).collect())
}

/// Drops what comes before the last `@` in every address. Git leaves out passwords itself, but not in
/// every message, and a token can also be the user name.
fn without_logins(text: &str) -> String {
    let mut parts = text.split("://");
    let mut clean: String = parts.next().unwrap_or_default().into();
    for part in parts {
        let end = part.find(char::is_whitespace).unwrap_or(part.len());
        let start = part[..end].rfind('@').map_or(0, |at| at + 1);
        clean.push_str("://");
        clean.push_str(&part[start..]);
    }
    clean
}

/// Whether this process can be asked something in a terminal. Its stdin does not tell, because `ssh`
/// opens the terminal itself.
fn has_terminal() -> bool {
    cfg!(not(unix)) || fs::File::open("/dev/tty").is_ok()
}

/// How a child ended, if it did. It is not collected yet, so its ID cannot pass to another process.
#[cfg(unix)]
fn end_of(child: &mut Child) -> io::Result<Option<Result<(), String>>> {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let id = Pid::from_child(child);
    let options = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
    let status = rustix::io::retry_on_intr(|| waitid(WaitId::Pid(id), options))?;
    Ok(status.map(|status| match status.exit_status() {
        Some(0) => Ok(()),
        Some(code) => Err(format!("exit status: {code}")),
        None => Err("it was ended by a signal".into()),
    }))
}

#[cfg(not(unix))]
fn end_of(child: &mut Child) -> io::Result<Option<Result<(), String>>> {
    let end = |status: std::process::ExitStatus| {
        if status.success() {
            Ok(())
        } else {
            Err(status.to_string())
        }
    };
    Ok(child.try_wait()?.map(end))
}

/// Ends a command, and if it ran apart, also everything it started that still runs. In a terminal,
/// those share a group with Buddy and are left alone.
#[cfg(unix)]
fn stop(child: &mut Child, is_apart: bool) {
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process, kill_process_group, test_kill_process_group};
    let id = Pid::from_child(child);
    if matches!(end_of(child), Ok(None)) {
        // Asked first, git removes its lock files.
        let _ = if is_apart {
            kill_process_group(id, Signal::TERM)
        } else {
            kill_process(id, Signal::TERM)
        };
        let moment = Instant::now() + Duration::from_secs(2);
        while matches!(end_of(child), Ok(None)) && Instant::now() < moment {
            thread::sleep(Duration::from_millis(5));
        }
    }
    // The child was not collected, so the group still is its own.
    if is_apart {
        let _ = kill_process_group(id, Signal::KILL);
    }
    let _ = child.kill();
    let _ = child.wait();
    // They end by themselves now. Only then may another run start. On macOS, a group whose last
    // process is still ending already refuses signals, so only "no such process" means that it is gone.
    let moment = Instant::now() + VANISH;
    while is_apart && test_kill_process_group(id) != Err(Errno::SRCH) && Instant::now() < moment {
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(not(unix))]
fn stop(child: &mut Child, _is_apart: bool) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_that_could_run_something_are_refused() {
        for url in [
            "",
            "-",
            "--upload-pack=touch /tmp/x",
            "ext::sh -c true",
            "::x",
            "a+b.c-d::x",
            "ext://x",
            "http://example.com/a.git",
            "HTTPS://example.com/a.git",
            "https://example.com/a\n.git",
            "/tmp/a\x1b[2J",
        ] {
            assert!(parse_url(url).is_err(), "{url:?}");
        }
    }

    #[test]
    fn known_addresses_are_kept_and_local_paths_become_absolute() {
        for url in [
            "https://github.com/someone/buddy-events.git",
            "https://token@github.com/someone/buddy-events",
            "ssh://git@[::1]:22/buddy.git",
            "git@github.com:someone/buddy-events.git",
            "file:///tmp/a.git",
            // Windows puts a drive in front of it, and allows no colon in a name.
            #[cfg(unix)]
            "/tmp/a::b.git",
            #[cfg(windows)]
            r"C:\tmp\a.git",
        ] {
            assert_eq!(parse_url(url).as_deref(), Ok(url));
        }
        let absolute = path::absolute("some/a:b.git").unwrap();
        assert_eq!(
            parse_url("some/a:b.git").as_deref(),
            Ok(absolute.to_str().unwrap())
        );
    }

    #[test]
    fn an_address_is_shown_without_its_login() {
        for (url, shown) in [
            ("https://host/a.git", "https://host/a.git"),
            ("https://me:t0k en/x@y@host/a.git", "https://host/a.git"),
            ("ssh://git@[::1]:22/a.git", "ssh://[::1]:22/a.git"),
            ("git@host:me/a@b.git", "host:me/a@b.git"),
            ("/tmp/a@b.git", "/tmp/a@b.git"),
        ] {
            assert_eq!(without_login(url), shown);
        }
    }

    #[test]
    fn a_failure_is_one_clean_line_without_the_login() {
        let said =
            "Warning: noise\nremote: hello\n\nfatal: no 'https://me:t0ken@host/a'\x1b[2J\nmore";
        assert_eq!(reason(said, true).unwrap(), "no 'https://host/a'?[2J");
        let two = "no ssh://git@a/b or https://t0k/en@c/d, ask me@e";
        assert_eq!(without_logins(two), "no ssh://a/b or https://c/d, ask me@e");
        assert_eq!(reason("\n", true), None);
        assert_eq!(reason(&"x".repeat(1000), true).unwrap().len(), SHOWN);
    }

    #[test]
    fn a_login_that_crosses_a_limit_is_not_shown_in_part() {
        // At every distance from the cut, so that it also falls within the login.
        for before in SHOWN - 40..SHOWN {
            let said = format!("{} https://me:t0ken@host/a\n", "x".repeat(before));
            let line = reason(&said, true).unwrap();
            assert!(!line.contains("me") && !line.contains("t0"), "{line}");
        }
        // The capture ended before the `@`.
        let cut = "error: first\nfatal: no https://me:t0k";
        assert_eq!(reason(cut, false).unwrap(), "error: first");
        assert_eq!(reason("fatal: no https://me:t0k", false), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_complaint_longer_than_what_is_kept_shows_no_unfinished_line() {
        // The limit falls within the only line, right behind the start of a login.
        let filler = COMPLAINT - "https://me:t0k".len();
        let script = format!("printf '%{filler}s%s' '' 'https://me:t0ken@host/a' >&2; exit 3");
        let error = shell(&script, b"", LOCAL).unwrap_err().to_string();
        assert!(error.contains("exit status: 3"), "{error}");
    }

    #[cfg(unix)]
    fn shell(script: &str, input: &[u8], patience: Duration) -> io::Result<Vec<u8>> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        let limits = (patience, LARGEST_LOG);
        run(command, input, limits, true, &AtomicBool::new(false))
    }

    #[cfg(unix)]
    fn is_running(id: &str) -> bool {
        let id = rustix::process::Pid::from_raw(id.trim().parse().unwrap());
        rustix::process::test_kill_process(id.unwrap()).is_ok()
    }

    /// Starts a program that ignores SIGTERM, keeps the output open and writes its ID to `$FILE`.
    #[cfg(unix)]
    const STUBBORN: &str = r#"/bin/sh -c 'trap "" TERM; echo $$ > "$FILE"; exec /bin/sleep 30' &"#;

    #[cfg(unix)]
    #[test]
    fn what_a_command_started_ends_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("id");
        let written = "until [ -s \"$FILE\" ]; do /bin/sleep 0.01; done";
        // The command still runs, ended well while its output stays open, or failed.
        for (end, kind) in [
            ("wait", ErrorKind::TimedOut),
            ("exit 0", ErrorKind::TimedOut),
            ("exit 3", ErrorKind::Other),
        ] {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", &format!("{STUBBORN}\n{written}\n{end}")]);
            command.env("FILE", &file);
            let limits = (Duration::from_secs(1), ANSWER);
            let error = run(command, b"", limits, true, &AtomicBool::new(false)).unwrap_err();
            assert_eq!(error.kind(), kind, "{end}");
            let id = fs::read_to_string(&file).unwrap();
            assert!(!is_running(&id), "{end}: {id} still runs");
            fs::remove_file(&file).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_cancelled_command_may_clean_up_and_no_other_starts() {
        let dir = tempfile::tempdir().unwrap();
        let (file, clean) = (dir.path().join("id"), dir.path().join("clean"));
        for is_apart in [true, false] {
            let cancelled = AtomicBool::new(false);
            let script = r#"trap 'echo > "$CLEAN"; exit 1' TERM; echo $$ > "$FILE"
                while :; do /bin/sleep 0.05; done"#;
            let start = || {
                let mut command = Command::new("/bin/sh");
                command.args(["-c", script]);
                command.env("FILE", &file).env("CLEAN", &clean);
                run(command, b"", (LOCAL, ANSWER), is_apart, &cancelled)
            };
            thread::scope(|scope| {
                scope.spawn(|| {
                    while fs::read(&file).map_or(true, |id| id.is_empty()) {
                        thread::sleep(Duration::from_millis(5));
                    }
                    cancelled.store(true, Ordering::Relaxed);
                });
                assert_eq!(start().unwrap_err().kind(), ErrorKind::Interrupted);
            });
            assert!(!is_running(&fs::read_to_string(&file).unwrap()));
            fs::remove_file(&clean).unwrap();
            fs::remove_file(&file).unwrap();
            assert_eq!(start().unwrap_err().kind(), ErrorKind::Interrupted);
            assert!(!file.exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_command_that_hangs_is_given_up() {
        let start = Instant::now();
        for script in ["exec /bin/sleep 20", "/bin/sleep 20 &"] {
            let error = shell(script, b"", Duration::from_millis(50)).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::TimedOut, "{script}");
        }
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn long_input_and_a_stderr_that_stays_open_do_not_hold_it_up() {
        let start = Instant::now();
        let input = b"0123456789abcdef".repeat(64 * 1024);
        let script = "/bin/cat; /bin/sleep 20 >/dev/null &";
        let output = shell(script, &input, Duration::from_secs(10)).unwrap();
        assert!(output == input);
        let error = shell("/bin/sleep 20 >/dev/null & echo no >&2; exit 3", b"", LOCAL);
        assert_eq!(error.unwrap_err().to_string(), "no");
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
