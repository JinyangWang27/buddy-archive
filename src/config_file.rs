//! A settings file that belongs to another program. It is read once and replaced as a whole.

use std::ffi::OsString;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, ErrorKind, Write};
use std::path::{self, Path, PathBuf};

use uuid::Uuid;

use crate::store::read_if_any;

pub struct ConfigFile {
    named: PathBuf,
    /// The same file without symbolic links on the way. Replacing a link would cut off everyone else
    /// who shares the file.
    real: PathBuf,
    content: Option<Vec<u8>>,
}

impl ConfigFile {
    /// Reads the file. It may be missing.
    pub fn open(path: &Path) -> io::Result<Self> {
        let named = path::absolute(path)?;
        let real = resolve(&named)?;
        let content = read_if_any(&real)?;
        Ok(Self {
            named,
            real,
            content,
        })
    }

    /// The path as the user knows it.
    pub fn named(&self) -> &Path {
        &self.named
    }

    /// The file that would be replaced.
    pub fn real(&self) -> &Path {
        &self.real
    }

    pub fn content(&self) -> Option<&[u8]> {
        self.content.as_deref()
    }

    /// Where `replace` keeps the previous content.
    pub fn backup(&self) -> PathBuf {
        let mut path = OsString::from(&self.real);
        path.push(".buddy-backup");
        path.into()
    }

    /// Writes new content, after a backup of the old one. Refuses if the file changed since `open`,
    /// or if its
    /// path now leads elsewhere, because the user may have thought about it for a while.
    pub fn replace(&self, content: &[u8]) -> io::Result<()> {
        if resolve(&self.named)? != self.real {
            return Err(io::Error::other(
                "it leads to another file than before, so nothing was written. Run the command again",
            ));
        }
        if read_if_any(&self.real)? != self.content {
            return Err(io::Error::other(
                "it changed in the meantime, so nothing was written. Run the command again",
            ));
        }
        let Some(old) = &self.content else {
            if let Some(directory) = self.real.parent() {
                fs::create_dir_all(directory)?;
            }
            return write_whole(&self.real, content, None);
        };
        let permissions = fs::metadata(&self.real)?.permissions();
        write_whole(&self.backup(), old, Some(&permissions))?;
        write_whole(&self.real, content, Some(&permissions))
    }
}

/// Where a path leads once all links are followed. A missing file is where its path says.
fn resolve(named: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(named) {
        Ok(real) if !real.is_file() => Err(io::Error::other("it is not a file")),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if fs::symlink_metadata(named).is_ok() {
                return Err(io::Error::other("it is a link to a file that is missing"));
            }
            Ok(named.into())
        }
        result => result,
    }
}

/// Readers see the old content or the new one, never a part.
fn write_whole(path: &Path, content: &[u8], permissions: Option<&Permissions>) -> io::Result<()> {
    let draft = path.with_file_name(format!(".buddy-draft.{}", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if permissions.is_some() {
        // The old file may be private, so the draft is from the start.
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    let write = || {
        let mut file = options.open(&draft)?;
        file.write_all(content)?;
        if let Some(permissions) = permissions {
            file.set_permissions(permissions.clone())?;
        }
        file.sync_all()?;
        fs::rename(&draft, path)
    };
    let result = write();
    if result.is_err() {
        let _ = fs::remove_file(&draft);
    }
    result
}
