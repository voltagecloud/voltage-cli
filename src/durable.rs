//! Durable private files for hold invoices: a preimage, the reservation of a payment hash,
//! and the record of a settlement request.
//!
//! Each of these must survive a crash or power loss before the command goes on, or before a
//! hash is shown or a request leaves the process. Success therefore means the file's data and
//! its directory entries, including every directory this module created, were flushed to
//! disk. A flush failure is an error, also on a retry of an earlier attempt.
//!
//! This is only available where owner-only files and directory flushes can be guaranteed,
//! which is Unix. Elsewhere every function refuses, so nothing is stored with weaker
//! protection and no step is silently skipped.

use crate::{
    Error, Result,
    config::{new_private, private_dir},
};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};
use uuid::Uuid;

/// Refuse on a platform where owner-only access cannot be guaranteed for `what`.
pub fn require_private_files(what: &str) -> Result<()> {
    if cfg!(unix) {
        return Ok(());
    }
    Err(Error::usage(format!(
        "{what} is not available on this platform: the CLI cannot guarantee private files here"
    ))
    .with_hint(
        "Hold invoices need files that only their owner can open and that survive a crash. Use Linux, macOS, or WSL.",
    ))
}

/// The directory that holds `path`, which is `.` for a bare file name.
pub fn parent_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn failed(what: &str, path: &Path, error: impl std::fmt::Display) -> Error {
    Error::usage(format!(
        "Cannot flush {what} {} to disk: {error}",
        path.display()
    ))
}

fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(all(test, unix))]
    faults::check(faults::Kind::Directory).map_err(|error| failed("directory", dir, error))?;
    require_private_files("Flushing a directory")?;
    File::open(dir)
        .and_then(|handle| handle.sync_all())
        .map_err(|error| failed("directory", dir, error))
}

/// Flush a file that already exists and the directory entry that names it.
pub fn resync(path: &Path) -> Result<()> {
    #[cfg(all(test, unix))]
    faults::check(faults::Kind::File).map_err(|error| failed("file", path, error))?;
    require_private_files("Flushing a file")?;
    File::open(path)
        .and_then(|handle| handle.sync_all())
        .map_err(|error| failed("file", path, error))?;
    sync_dir(parent_of(path))
}

/// Create or verify an owner-only directory, then flush it and its parent. That covers a
/// directory an earlier attempt created whose entry never reached the disk.
pub fn create_private_dir(path: &Path) -> Result<()> {
    require_private_files("A private directory")?;
    let mut created = Vec::new();
    let mut next = Some(path);
    while let Some(dir) = next.filter(|dir| !dir.as_os_str().is_empty() && !dir.exists()) {
        created.push(dir);
        next = dir.parent();
    }
    private_dir(path)?;
    for dir in created.into_iter().chain([path]) {
        sync_dir(dir)?;
        sync_dir(parent_of(dir))?;
    }
    Ok(())
}

/// Create `path` with owner-only permissions and exactly `bytes`, never replacing a file.
/// Readers see the whole file or none: the content is flushed under a temporary name, linked
/// into place, and the directory is flushed before this returns. On failure nothing stays.
pub fn create_new(path: &Path, bytes: &[u8]) -> Result<()> {
    require_private_files("A private file")?;
    let dir = parent_of(path);
    let temp = dir.join(format!(".{}.tmp", Uuid::new_v4()));
    let staged = (|| {
        let mut file = new_private(&temp)?;
        #[cfg(all(test, unix))]
        faults::check(faults::Kind::File).map_err(|error| failed("file", &temp, error))?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| failed("file", &temp, error))?;
        fs::hard_link(&temp, path)
            .map_err(|error| Error::usage(format!("Cannot create {}: {error}", path.display())))
    })();
    let _ = fs::remove_file(&temp);
    staged?;
    sync_dir(dir).inspect_err(|_| {
        // Nothing has used the file yet, so leave no entry whose durability is unknown.
        let _ = fs::remove_file(path);
    })
}

/// Failures that a test makes the flushes report.
#[cfg(all(test, unix))]
pub(crate) mod faults {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum Kind {
        File,
        Directory,
    }

    thread_local! {
        static FAULT: Cell<Option<Kind>> = const { Cell::new(None) };
    }

    /// Fail every flush of `kind` in this thread until cleared with `None`.
    pub(crate) fn set(kind: Option<Kind>) {
        FAULT.with(|fault| fault.set(kind));
    }

    pub(super) fn check(kind: Kind) -> std::io::Result<()> {
        if FAULT.with(Cell::get) == Some(kind) {
            return Err(std::io::Error::other("injected flush failure"));
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    fn root() -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_new_file_is_private_complete_and_never_replaced() {
        let dir = root();
        let path = dir.path().join("record");
        create_new(&path, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(create_new(&path, b"second").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert_eq!(listing(dir.path()), ["record"]);
    }

    #[test]
    fn a_failed_flush_is_an_error_and_leaves_no_file_so_a_retry_succeeds() {
        let dir = root();
        let path = dir.path().join("record");
        for kind in [faults::Kind::File, faults::Kind::Directory] {
            faults::set(Some(kind));
            let error = create_new(&path, b"data").unwrap_err().to_string();
            assert!(error.contains("Cannot flush"), "{error}");
            assert!(listing(dir.path()).is_empty(), "{kind:?}");
        }
        faults::set(None);
        create_new(&path, b"data").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"data");
    }

    #[test]
    fn an_existing_file_is_flushed_again_and_a_failure_is_not_forgotten() {
        let dir = root();
        let path = dir.path().join("record");
        create_new(&path, b"data").unwrap();
        resync(&path).unwrap();
        for kind in [faults::Kind::File, faults::Kind::Directory] {
            faults::set(Some(kind));
            assert!(resync(&path).is_err(), "{kind:?}");
        }
        faults::set(None);
        resync(&path).unwrap();
        assert!(resync(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn new_directories_and_their_parents_are_flushed_and_a_failure_is_an_error() {
        let dir = root();
        let nested = dir.path().join("one/two");
        faults::set(Some(faults::Kind::Directory));
        assert!(create_private_dir(&nested).is_err());
        // The attempt created the directories; the retry still flushes them.
        assert!(nested.is_dir());
        assert!(create_private_dir(&nested).is_err());
        faults::set(None);
        create_private_dir(&nested).unwrap();
        assert_eq!(
            fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}

#[cfg(all(test, not(unix)))]
mod tests {
    use super::*;

    #[test]
    fn every_operation_refuses_without_writing_where_privacy_cannot_be_guaranteed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("record");
        for error in [
            create_new(&path, b"data").unwrap_err(),
            create_private_dir(&dir.path().join("made")).unwrap_err(),
            resync(dir.path()).unwrap_err(),
            require_private_files("A hold preimage").unwrap_err(),
        ] {
            assert!(error.to_string().contains("not available on this platform"));
        }
        assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
    }
}
