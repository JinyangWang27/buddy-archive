//! Puts the stand-in for `rex` where the real one is outside of the terminals of Rex.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Where Rex keeps its command, below the user's home.
pub const REX_IN_HOME: &str = if cfg!(target_os = "macos") {
    "Library/Application Support/com.superlogical.rex/RexServer/Versions/Current/\
     Rex Server.app/Contents/MacOS/rex"
} else {
    ".local/bin/rex"
};

/// Moves the stand-in for `rex` from the `PATH` to that place. A file that cannot be started stays behind.
pub fn move_rex_home(on_path: &Path, home: &Path) {
    let known = home.join(REX_IN_HOME);
    fs::create_dir_all(known.parent().unwrap()).unwrap();
    fs::rename(on_path, known).unwrap();
    fs::write(on_path, "").unwrap();
    fs::set_permissions(on_path, fs::Permissions::from_mode(0o644)).unwrap();
}
