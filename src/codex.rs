//! Finds the terminal pane of a Codex session.
//!
//! Interactive sessions usually share a background server, which also runs their hooks. Such a hook has
//! no variable, terminal or parent that leads to its session. What it does know is the session's working
//! directory. So the pane is that of the one Codex process with a terminal in this directory, if there
//! is exactly one. This is a guess, and the record says so.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::pane::{Pane, WORKSPACE};
use crate::store::KnownPane;

/// How long the list of processes may take.
const GLANCE: Duration = Duration::from_millis(500);
/// How long a search may take. Some hooks of Codex are stopped after three seconds.
const PATIENCE: Duration = Duration::from_millis(900);
/// How long after that the hook goes on without an answer.
const LAST_MOMENT: Duration = Duration::from_millis(100);
/// With more Codex processes than this, none is looked at.
const MOST: usize = 8;
/// The name of the program, and the command that makes it a server.
const PROGRAM: &str = "codex";
const SERVER: &str = "app-server";

/// Where a session was found.
pub struct Found {
    pub known: KnownPane,
    /// Of cmux, as the process has it in its environment. Not checked yet.
    pub workspace: Option<String>,
}

/// The processes of this device at one moment, as far as a hook of Codex has to know them.
struct Processes {
    /// Lines of process ID, parent ID, terminal, user ID and program.
    table: String,
    deadline: Instant,
}

impl Processes {
    fn look(deadline: Instant) -> Option<Self> {
        let table = system::processes(deadline.min(Instant::now() + GLANCE))?;
        Some(Self { table, deadline })
    }

    /// Whether the process that started this hook is attached to a terminal. The hook itself never is,
    /// because Codex gives it a session of its own. `None` if that process is not in the table.
    fn host_has_terminal(&self) -> Option<bool> {
        terminal_of_parent(&self.table, system::group()?).map(is_terminal)
    }

    /// The pane of the one Codex process with a terminal in this directory. `None` if there are several,
    /// or if anything about them is in doubt.
    fn search(&self, folder: &Path) -> Option<Found> {
        let candidates = candidates(&self.table, system::user()?);
        if candidates.is_empty() || candidates.len() > MOST {
            return None;
        }
        let folder = resolve(folder)?;
        let folders = system::folders(&candidates, self.deadline)?;
        let is_server = |pid| is_server(&system::arguments(pid, self.deadline)?);
        let pid = only_one_in(&folder, &folders, self.deadline, resolve, is_server)?;
        let variables = system::variables(pid, self.deadline)?;
        let value = |wanted: &str| {
            let (_, value) = variables.iter().find(|(name, _)| *name == wanted)?;
            Some(value.clone())
        };
        let known = KnownPane::inferred(Pane::from_vars(value)?);
        let workspace = value(WORKSPACE);
        Some(Found { known, workspace })
    }
}

/// Where the session of this hook is. `own` is what the hook's variables name. A background server that
/// several terminals share keeps those of the terminal that happened to start it, so `own` only counts if
/// Codex itself has a terminal. If it has none, the session is looked for by its working directory.
///
/// Returns within `PATIENCE`. Reading a directory on a dead network drive can take forever, and nothing
/// can stop that. So this runs on a thread of its own, which only reads. If it is stuck, it is left behind
/// and ends with this process.
pub fn find(own: Option<Found>, folder: Option<&Path>) -> Option<Found> {
    let deadline = Instant::now() + PATIENCE;
    let folder = folder.map(Path::to_path_buf);
    // The search gives up a little earlier, to stop a program that still runs.
    within(deadline + LAST_MOMENT, move || {
        let processes = Processes::look(deadline)?;
        if processes.host_has_terminal()? {
            own
        } else {
            processes.search(&folder?)
        }
    })?
}

/// Does this on another thread, and returns without an answer if there is none in time.
fn within<T: Send + 'static>(
    deadline: Instant,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (sender, receiver) = mpsc::channel();
    thread::Builder::new()
        // Nobody may be waiting any more.
        .spawn(move || sender.send(work()))
        .ok()?;
    let left = deadline.saturating_duration_since(Instant::now());
    receiver.recv_timeout(left).ok()
}

/// The directory behind every link. A path that is not absolute would depend on where the hook runs.
fn resolve(folder: &Path) -> Option<PathBuf> {
    folder
        .is_absolute()
        .then(|| fs::canonicalize(folder).ok())?
}

/// The one process in this directory that is no server. One whose directory cannot be resolved could be
/// in the same, so then there is no answer.
fn only_one_in(
    folder: &Path,
    folders: &[(i32, PathBuf)],
    deadline: Instant,
    resolve: impl Fn(&Path) -> Option<PathBuf>,
    is_server: impl Fn(i32) -> Option<bool>,
) -> Option<i32> {
    let mut found = None;
    for (pid, its_folder) in folders {
        if Instant::now() >= deadline {
            return None;
        }
        if resolve(its_folder)? == folder && !is_server(*pid)? && found.replace(*pid).is_some() {
            return None;
        }
    }
    found
}

/// Without a terminal, the column holds `?`, `??` or `-`.
fn is_terminal(column: &str) -> bool {
    column.contains(char::is_alphanumeric)
}

/// The terminal column of the parent of `leader`. Only the parent counts. A server without a terminal
/// may itself have been started by a program that has one.
fn terminal_of_parent(table: &str, leader: i32) -> Option<&str> {
    let find = |wanted: i32| {
        table.lines().find_map(|line| {
            let mut fields = line.split_whitespace();
            let pid: i32 = fields.next()?.parse().ok()?;
            let parent: i32 = fields.next()?.parse().ok()?;
            (pid == wanted).then(|| (parent, fields.next().unwrap_or_default()))
        })
    };
    let (parent, _) = find(leader)?;
    find(parent).map(|(_, terminal)| terminal)
}

/// This user's processes that run Codex in a terminal. Lines of another shape are skipped.
fn candidates(table: &str, user: u32) -> Vec<i32> {
    let candidate = |line: &str| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [pid, _, terminal, owner, PROGRAM] = fields[..] else {
            return None;
        };
        let is_mine = owner.parse() == Ok(user);
        // Zero and negative numbers stand for more than one process.
        let pid = pid.parse().ok().filter(|&pid: &i32| pid > 0)?;
        (is_mine && is_terminal(terminal)).then_some(pid)
    };
    table.lines().filter_map(candidate).collect()
}

/// Whether these arguments, the program first, start the server. `None` if that cannot be told: the
/// word is somewhere else, where it may follow an option or be part of a prompt, or other words follow
/// it. On macOS the arguments arrive as single words, so a prompt can begin with it too.
fn is_server(arguments: &[String]) -> Option<bool> {
    match arguments.iter().skip(1).position(|word| word == SERVER) {
        None => Some(false),
        Some(0) => match arguments.get(2) {
            Some(next) if !next.starts_with('-') => None,
            _ => Some(true),
        },
        Some(_) => None,
    }
}

/// The variables in `VARIABLES`, and nothing else of an environment.
type Variables = Vec<(&'static str, String)>;

#[cfg(unix)]
mod system {
    use std::process::Command;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    #[cfg(target_os = "linux")]
    pub use super::linux::{arguments, folders, variables};
    #[cfg(target_os = "macos")]
    pub use super::macos::{arguments, folders, variables};
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub use super::nowhere::{arguments, folders, variables};

    pub fn processes(deadline: Instant) -> Option<String> {
        let mut command = Command::new("ps");
        command.args(["-A", "-o", "pid=", "-o", "ppid=", "-o", "tty="]);
        command.args(["-o", "uid=", "-o", "ucomm="]);
        output(command, deadline)
    }

    pub fn output(command: Command, deadline: Instant) -> Option<String> {
        let output = crate::pane::run(command, deadline, &AtomicBool::new(false))?;
        Some(String::from_utf8_lossy(&output).into_owned())
    }

    pub fn group() -> Option<i32> {
        Some(rustix::process::getpgrp().as_raw_nonzero().get())
    }

    pub fn user() -> Option<u32> {
        Some(rustix::process::geteuid().as_raw())
    }
}

#[cfg(not(unix))]
mod system {
    use std::time::Instant;

    pub use super::nowhere::{arguments, folders, variables};

    pub fn processes(_: Instant) -> Option<String> {
        None
    }

    pub fn group() -> Option<i32> {
        None
    }

    pub fn user() -> Option<u32> {
        None
    }
}

/// Systems where nobody has tried to look into another process.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod nowhere {
    use std::path::PathBuf;
    use std::time::Instant;

    pub fn folders(_: &[i32], _: Instant) -> Option<Vec<(i32, PathBuf)>> {
        None
    }

    pub fn arguments(_: i32, _: Instant) -> Option<Vec<String>> {
        None
    }

    pub fn variables(_: i32, _: Instant) -> Option<super::Variables> {
        None
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::Instant;

    use super::Variables;
    use super::system::output;
    use crate::pane::VARIABLES;

    /// Every candidate has to be in the answer. One that is missing could be in the same directory.
    pub fn folders(pids: &[i32], deadline: Instant) -> Option<Vec<(i32, PathBuf)>> {
        let list: Vec<String> = pids.iter().map(i32::to_string).collect();
        let mut command = Command::new("lsof");
        // Without a UTF-8 locale it writes other letters as escapes.
        command.env("LC_ALL", "en_US.UTF-8");
        command.args(["-a", "-p", &list.join(","), "-d", "cwd", "-Fn"]);
        let folders = parse_folders(&output(command, deadline)?);
        let folder = |&pid: &i32| folders.iter().find(|(known, _)| *known == pid).cloned();
        pids.iter().map(folder).collect()
    }

    /// Each line starts with a letter for what follows, here `p` for a process and `n` for a name.
    fn parse_folders(text: &str) -> Vec<(i32, PathBuf)> {
        let mut pid = None;
        let mut folders = Vec::new();
        for line in text.lines() {
            if let Some(number) = line.strip_prefix('p') {
                pid = number.parse().ok();
            } else if let (Some(pid), Some(path)) = (pid, line.strip_prefix('n')) {
                folders.push((pid, path.into()));
            }
        }
        folders
    }

    /// Split at every space, so an argument with spaces becomes several.
    pub fn arguments(pid: i32, deadline: Instant) -> Option<Vec<String>> {
        let line = command_line(pid, "-ww", deadline)?;
        Some(line.split(' ').map(Into::into).collect())
    }

    pub fn variables(pid: i32, deadline: Instant) -> Option<Variables> {
        let arguments = command_line(pid, "-ww", deadline)?;
        parse_variables(&command_line(pid, "-Eww", deadline)?, &arguments)
    }

    /// One line, because `ps` writes a line break within it as `\012`. An answer that was cut off has no
    /// line break at its end.
    fn command_line(pid: i32, options: &str, deadline: Instant) -> Option<String> {
        let mut command = Command::new("ps");
        command.args([options, "-o", "command=", "-p", &pid.to_string()]);
        let text = output(command, deadline)?;
        let line = text.strip_suffix('\n')?;
        (!line.contains('\n')).then(|| line.into())
    }

    /// Picks the wanted variables from a line that holds the arguments and then the environment, all
    /// joined by spaces. `None` if it is not clear where one of them starts or ends.
    ///
    /// A variable starts at a word like `NAME=` that occurs once, and ends before the next word that
    /// starts a variable. Another word with a `=` could be part of the value or not.
    fn parse_variables(line: &str, arguments: &str) -> Option<Variables> {
        let environment = line.strip_prefix(arguments)?;
        if !environment.is_empty() && !environment.starts_with(' ') {
            return None;
        }
        let words: Vec<&str> = environment.split(' ').collect();
        let mut variables = Vec::new();
        for name in VARIABLES {
            let value_in = |word: &str| Some(word.strip_prefix(name)?.strip_prefix('=')?.len());
            let mut starts = (0..words.len()).filter(|&at| value_in(words[at]).is_some());
            let Some(start) = starts.next() else {
                continue;
            };
            if starts.next().is_some() {
                return None;
            }
            let rest = &words[start + 1..];
            let more = rest.iter().take_while(|word| !word.contains('=')).count();
            if rest.get(more).is_some_and(|word| !starts_variable(word)) {
                return None;
            }
            let text = words[start..=start + more].join(" ");
            let value = &text[name.len() + 1..];
            // Written in place of something else.
            if value.contains(['\\', char::REPLACEMENT_CHARACTER]) {
                return None;
            }
            variables.push((name, value.into()));
        }
        Some(variables)
    }

    fn starts_variable(word: &str) -> bool {
        word.split_once('=').is_some_and(|(name, _)| {
            name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const ARGUMENTS: &str = "codex fix TMUX=/not/this,1,0 now";

        fn parse(environment: &str) -> Option<Variables> {
            parse_variables(&format!("{ARGUMENTS}{environment}"), ARGUMENTS)
        }

        #[test]
        fn only_wanted_variables_are_taken_from_the_environment() {
            let found = parse(
                " HOME=/Users/a b KEY=x y\\012z TMUX_PANE=%3 TMUX=/tmp/a b/default,7,0 MY_TMUX=no \
                 REX_BLOCK= X=1 TERM_PROGRAM=tmux",
            );
            let expected = [
                ("TERM_PROGRAM", "tmux"),
                ("TMUX_PANE", "%3"),
                ("TMUX", "/tmp/a b/default,7,0"),
                ("REX_BLOCK", ""),
            ];
            let mut found = found.unwrap();
            found.sort();
            let mut expected = expected.map(|(name, value)| (name, value.to_string()));
            expected.sort();
            assert_eq!(found, expected);
            // An environment that may not be read is left out.
            assert_eq!(parse(""), Some(Vec::new()));
        }

        #[test]
        fn a_variable_without_clear_bounds_is_no_answer() {
            for unclear in [
                " TMUX_PANE=%3 NOTE=set TMUX_PANE=%4",
                " TMUX=/tmp/a /b=c,7,0",
                " TMUX=/tmp/a BASH_FUNC_x%%=() {",
                " TMUX=/tmp/a\\012b",
                " TMUX=/tmp/\u{fffd}",
                "TMUX=/tmp/a",
            ] {
                assert_eq!(parse(unclear), None, "{unclear}");
            }
            assert_eq!(parse_variables("codex TMUX_PANE=%3", "other"), None);
        }

        #[test]
        fn folders_belong_to_the_process_named_before_them() {
            let text = "p12\nfcwd\nn/a b\npx\nfcwd\nn/lost\np13\nfcwd\nn/c\n";
            let expected = [(12, "/a b".into()), (13, "/c".into())];
            assert_eq!(parse_folders(text), expected);
        }
    }
}

/// Reads `/proc`, where nothing has to be parsed. Tests run this on every Unix.
#[cfg(all(unix, any(target_os = "linux", test)))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod linux {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    use super::Variables;
    use crate::pane::VARIABLES;

    const PROC: &str = "/proc";

    pub fn folders(pids: &[i32], _: Instant) -> Option<Vec<(i32, PathBuf)>> {
        folders_in(Path::new(PROC), pids)
    }

    pub fn arguments(pid: i32, _: Instant) -> Option<Vec<String>> {
        arguments_in(Path::new(PROC), pid)
    }

    pub fn variables(pid: i32, _: Instant) -> Option<Variables> {
        variables_in(Path::new(PROC), pid)
    }

    /// Every candidate has to be readable. One that is not could be in the same directory.
    fn folders_in(proc: &Path, pids: &[i32]) -> Option<Vec<(i32, PathBuf)>> {
        let folder = |&pid| {
            let link = proc.join(format!("{pid}/cwd"));
            Some((pid, fs::read_link(link).ok()?))
        };
        pids.iter().map(folder).collect()
    }

    fn arguments_in(proc: &Path, pid: i32) -> Option<Vec<String>> {
        let text = fs::read(proc.join(format!("{pid}/cmdline"))).ok()?;
        // Each argument ends with a NUL, the last one too. That end is not one more argument.
        let text = text.strip_suffix(&[0]).unwrap_or(&text);
        let words = text.split(|&byte| byte == 0);
        Some(words.map(|w| String::from_utf8_lossy(w).into()).collect())
    }

    fn variables_in(proc: &Path, pid: i32) -> Option<Variables> {
        let text = fs::read(proc.join(format!("{pid}/environ"))).ok()?;
        let mut variables = Vec::new();
        for entry in text.split(|&byte| byte == 0) {
            for name in VARIABLES {
                let value = entry.strip_prefix(name.as_bytes());
                let Some(value) = value.and_then(|rest| rest.strip_prefix(b"=")) else {
                    continue;
                };
                // Set twice, so programs may disagree about its value.
                if variables.iter().any(|(known, _)| *known == name) {
                    return None;
                }
                variables.push((name, String::from_utf8(value.into()).ok()?));
            }
        }
        Some(variables)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_process_is_read_from_its_files() {
            let proc = tempfile::tempdir().unwrap();
            let dir = proc.path().join("12");
            fs::create_dir(&dir).unwrap();
            std::os::unix::fs::symlink("/a b", dir.join("cwd")).unwrap();
            fs::write(dir.join("cmdline"), "codex\0say app-server\0").unwrap();
            let environ = "KEY=x TMUX_PANE=%9\0TMUX_PANE=%3\0TMUX=/a b=c,1,0\0MY_TMUX=no\0";
            fs::write(dir.join("environ"), environ).unwrap();

            assert_eq!(
                folders_in(proc.path(), &[12]),
                Some(vec![(12, "/a b".into())])
            );
            assert_eq!(folders_in(proc.path(), &[12, 13]), None);
            let arguments = arguments_in(proc.path(), 12).unwrap();
            assert_eq!(super::super::is_server(&arguments), Some(false));
            assert_eq!(arguments, ["codex", "say app-server"]);
            for (line, expected) in [
                ("codex\0app-server\0", Some(true)),
                ("codex\0app-server\0--listen\0", Some(true)),
                ("codex\0app-server docs need an update\0", Some(false)),
                ("codex\0app-server\0\0", None),
            ] {
                fs::write(dir.join("cmdline"), line).unwrap();
                let arguments = arguments_in(proc.path(), 12).unwrap();
                assert_eq!(super::super::is_server(&arguments), expected, "{line:?}");
            }
            let expected = vec![
                ("TMUX_PANE", "%3".to_string()),
                ("TMUX", "/a b=c,1,0".into()),
            ];
            assert_eq!(variables_in(proc.path(), 12), Some(expected));
            for broken in [&b"TMUX=a\0TMUX=b\0"[..], b"TMUX=\xff\0"] {
                fs::write(dir.join("environ"), broken).unwrap();
                assert_eq!(variables_in(proc.path(), 12), None);
            }
            assert_eq!(variables_in(proc.path(), 13), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_parent_of_the_hook_decides_whether_there_is_a_terminal() {
        // A hook at 30, its host at 20 and the terminal program that started the host at 10.
        let table = |host: &str| format!("  1 0 ??\n 10 1 ttys001\n 20 10 {host}\n 30 20 ??\n");
        let has_terminal = |table: &str| terminal_of_parent(table, 30).map(is_terminal);
        for terminal in ["ttys002", "pts/3"] {
            let table = table(terminal);
            assert_eq!(has_terminal(&table), Some(true), "{terminal}");
        }
        for none in ["??", "?", "-", ""] {
            assert_eq!(has_terminal(&table(none)), Some(false), "{none}");
        }
        for broken in ["", "garbage", "30", "30 20 ttys002", "30 x ttys002"] {
            assert_eq!(has_terminal(broken), None, "{broken}");
        }
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    #[test]
    fn a_folder_that_cannot_be_resolved_leaves_no_answer() {
        let here = Path::new("/here");
        let resolve = |path: &Path| match path.to_str()? {
            "/link" => Some("/here".into()),
            "/gone" => None,
            _ => Some(path.into()),
        };
        // Process 9 is the server, and nothing is known about 8.
        let is_server = |pid| (pid != 8).then_some(pid == 9);
        for (folders, expected) in [
            (&[(1, "/link"), (2, "/there")][..], Some(1)),
            (&[(1, "/here"), (9, "/here"), (8, "/there")], Some(1)),
            (&[(1, "/here"), (2, "/gone")], None),
            (&[(2, "/gone"), (1, "/here")], None),
            (&[(1, "/here"), (8, "/here")], None),
            (&[(1, "/here"), (2, "/link")], None),
            (&[(2, "/there")], None),
        ] {
            let folders: Vec<(i32, PathBuf)> = folders
                .iter()
                .map(|(pid, path)| (*pid, path.into()))
                .collect();
            let found = only_one_in(here, &folders, soon(), resolve, is_server);
            assert_eq!(found, expected, "{folders:?}");
            let late = only_one_in(here, &folders, Instant::now(), resolve, is_server);
            assert_eq!(late, None, "{folders:?}");
        }
    }

    #[test]
    fn only_an_absolute_path_that_exists_is_resolved() {
        let dir = tempfile::tempdir().unwrap();
        assert!(resolve(dir.path()).is_some());
        assert_eq!(resolve(&dir.path().join("gone")), None);
        assert_eq!(resolve(Path::new(".")), None);
    }

    #[test]
    fn a_file_system_that_hangs_does_not_hold_up_the_hook() {
        let start = Instant::now();
        let (_release, stuck) = mpsc::channel::<()>();
        let found = within(start + Duration::from_millis(50), move || {
            let folders = [(1, PathBuf::from("/dead")), (2, "/here".into())];
            // Returns only once the test is over.
            let resolve = |path: &Path| {
                let _ = stuck.recv();
                Some(path.into())
            };
            only_one_in(Path::new("/here"), &folders, soon(), resolve, |_| {
                Some(false)
            })
        });
        assert_eq!(found, None);
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(within(soon(), || 1), Some(1));
    }

    #[test]
    fn candidates_are_this_users_codex_processes_with_a_terminal() {
        let table = "\
            10 1 ttys001 501 codex\n\
            11 1 pts/3 501 codex\n\
            12 1 ?? 501 codex\n\
            13 1 ttys001 502 codex\n\
            14 1 ttys001 501 node\n\
            15 1 ttys001 501 codex helper\n\
            16 1 ttys001 501 codex-tui\n\
            x 1 ttys001 501 codex\n\
            0 1 ttys001 501 codex\n\
            -1 1 ttys001 501 codex\n\
            17 1 ttys001 x codex\n\
            codex\n\n";
        assert_eq!(candidates(table, 501), [10, 11]);
    }

    #[test]
    fn the_server_is_told_by_its_first_argument() {
        for (line, expected) in [
            ("codex", Some(false)),
            ("codex resume --last", Some(false)),
            ("/opt/bin/codex app-server --listen unix://", Some(true)),
            ("codex app-server", Some(true)),
            ("codex app-server documentation needs an update", None),
            ("codex -c a=b app-server", None),
            ("codex explain the app-server please", None),
        ] {
            let words: Vec<String> = line.split(' ').map(Into::into).collect();
            assert_eq!(is_server(&words), expected, "{line}");
        }
    }
}
