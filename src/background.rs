//! Short runs of this binary that hooks and views start and do not wait for.

use std::env;
use std::io;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;

use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag;

use crate::store::Store;

/// Runs a hidden command in a process of its own that holds none of this one's pipes. Never waits and
/// never fails. The command has to call `leave_terminal` first. It inherits the environment, in which
/// each of `variables` is set or, without a value, removed.
pub fn start(store: &Store, args: &[&str], variables: &[(&str, Option<&str>)]) {
    let spawn = || -> io::Result<Child> {
        let home = store.absolute_home()?;
        let mut command = Command::new(env::current_exe()?);
        for (name, value) in variables {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // It gets a console of its own that nobody sees, or closing the terminal would end it. Without
            // the last call it would hold the pipes of this process, although its own lead nowhere, and an
            // agent would wait for the hook until the sync is over.
            command
                .creation_flags(CREATE_NO_WINDOW)
                .inherit_handles(false);
        }
        command
            .args(args)
            // It may outlive the directory this process was started in.
            .current_dir(&home)
            .env("BUDDY_HOME", home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    if let Ok(mut child) = spawn() {
        // A view runs for days and must not collect dead processes. A hook just ends before this.
        let _ = thread::Builder::new().spawn(move || child.wait());
    }
}

/// Moves this process to a session without a terminal, so that nothing it runs can ask anything in the
/// middle of the user's work, and closing the pane does not end it. Fails in a process that leads its
/// group, which `start` never makes.
#[cfg(unix)]
pub fn leave_terminal() -> bool {
    rustix::process::setsid().is_ok()
}

/// On Windows, `start` has done this already.
#[cfg(not(unix))]
pub fn leave_terminal() -> bool {
    true
}

/// A signal ends the command this process runs first, so that it never outlives this one.
pub fn cancelled_by_signals() -> io::Result<Arc<AtomicBool>> {
    let cancelled = Arc::new(AtomicBool::new(false));
    for signal in [
        SIGINT,
        SIGTERM,
        #[cfg(unix)]
        signal_hook::consts::SIGHUP,
    ] {
        flag::register(signal, Arc::clone(&cancelled))?;
    }
    Ok(cancelled)
}
