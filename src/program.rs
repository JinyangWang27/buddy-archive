//! Finds the command of a terminal, which usually is on the `PATH` of its own panes only.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// What to start: the command on the `PATH`, else the one at the place its terminal is known to keep it.
/// Without either, the name alone, and starting it fails.
///
/// `known` must not come from a record, a log or another program, since it decides what runs.
pub fn find(name: &str, known: Option<PathBuf>) -> PathBuf {
    find_on(env::var_os("PATH").as_deref(), name, known)
}

fn find_on(path: Option<&OsStr>, name: &str, known: Option<PathBuf>) -> PathBuf {
    let is_there = path
        .is_some_and(|path| env::split_paths(path).any(|directory| can_run(&directory.join(name))));
    known
        .filter(|known| !is_there && can_run(known))
        .unwrap_or_else(|| name.into())
}

/// Whether the file is one that can be started. Another file of that name must not hide the known one.
fn can_run(file: &Path) -> bool {
    let Ok(meta) = file.metadata() else {
        return false;
    };
    // Asked for this user: a file that only others may start must not hide the known one either.
    #[cfg(unix)]
    let is_allowed = rustix::fs::access(file, rustix::fs::Access::EXEC_OK).is_ok();
    #[cfg(not(unix))]
    let is_allowed = true;
    meta.is_file() && is_allowed
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn the_path_comes_before_the_known_place_and_only_what_can_run_counts() {
        let dir = tempfile::tempdir().unwrap();
        let (on_path, known) = (dir.path().join("bin/rex"), dir.path().join("app/rex"));
        let set = |file: &Path, mode| {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "").unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(mode)).unwrap();
        };
        let path = env::join_paths([dir.path().join("empty"), dir.path().join("bin")]).unwrap();
        let found = |path| find_on(path, "rex", Some(known.clone()));
        let bare = Path::new("rex");

        assert_eq!(found(Some(&path)), bare);
        set(&known, 0o644);
        assert_eq!(found(Some(&path)), bare);
        set(&known, 0o755);
        assert_eq!(found(Some(&path)), known);
        assert_eq!(found(None), known);
        set(&on_path, 0o644);
        assert_eq!(found(Some(&path)), known);
        // Others may start it, this user may not. Root may start whatever anyone may.
        set(&on_path, 0o611);
        if !rustix::process::geteuid().is_root() {
            assert_eq!(found(Some(&path)), known);
        }
        set(&on_path, 0o755);
        assert_eq!(found(Some(&path)), bare);
        assert_eq!(find_on(None, "rex", None), bare);
    }
}
