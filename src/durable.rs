//! Durable private files for hold invoices: a preimage, the reservation of a payment hash,
//! and the record of a settlement request.
//!
//! Each of these must survive a crash or power loss before the command goes on, or before a
//! hash is shown or a request leaves the process. Success therefore means the file's data and
//! its directory entries, including every directory this module created, were flushed to
//! disk. A flush failure is an error, also on a retry of an earlier attempt.
//!
//! A file that is already published is never removed because its directory flush failed:
//! another caller may have found it and be about to flush and use it, and the next attempt
//! can only confirm what is still there. The error says so, and `resync` confirms the file.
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
    faults::check_directory(dir).map_err(|error| failed("directory", dir, error))?;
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

/// Whether this process may add entries to `dir`, so it could have created something there.
fn could_hold_entries(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|path| {
            // SAFETY: `path` is a valid NUL-terminated string for the whole call, `access`
            // only reads it, and it asks the kernel a question: it changes nothing.
            unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
        })
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        true
    }
}

/// Create or verify an owner-only directory, then flush it and every directory above it.
/// A retry cannot tell which directories an earlier attempt created, nor which flush failed,
/// so each attempt flushes the whole chain up to the root: the entry of each directory lives
/// in the one above. A directory above that cannot be read is skipped, because this process
/// could not have created anything inside it: a directory this process may write to is never
/// skipped, whatever its mode says about reading, so mode 0300 cannot hide a failed flush.
pub fn create_private_dir(path: &Path) -> Result<()> {
    require_private_files("A private directory")?;
    private_dir(path)?;
    let real = fs::canonicalize(path)
        .map_err(|error| Error::usage(format!("Cannot resolve {}: {error}", path.display())))?;
    for (depth, dir) in real.ancestors().enumerate() {
        match sync_dir(dir) {
            Err(_) if depth > 0 && !could_hold_entries(dir) => {}
            result => result?,
        }
    }
    Ok(())
}

/// Create `path` with owner-only permissions and exactly `bytes`, never replacing a file.
/// Readers see the whole file or none: the content is flushed under a temporary name, linked
/// into place, and the directory is flushed before this returns. A failure before the file is
/// linked leaves nothing; a failed directory flush keeps the published file for `resync`.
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
        #[cfg(all(test, unix))]
        faults::pause_before_link();
        fs::hard_link(&temp, path)
            .map_err(|error| Error::usage(format!("Cannot create {}: {error}", path.display())))
    })();
    let _ = fs::remove_file(&temp);
    staged?;
    // Keep the file when this fails: a concurrent caller may already have found it and
    // flushed it, and removing it would pull the record out from under that caller.
    sync_dir(dir).map_err(|error| {
        error.with_hint("The file was created but is not confirmed on disk, and it was kept.")
    })
}

/// Failures that a test makes the flushes report.
#[cfg(all(test, unix))]
pub(crate) mod faults {
    use std::{
        cell::{Cell, RefCell},
        path::{Path, PathBuf},
        sync::mpsc::{Receiver, Sender},
    };

    /// The longest either side of a paused flush waits for the other, so a failing test ends
    /// with an error instead of a hang, and a paused flush always goes on by itself.
    pub(crate) const BOUND: std::time::Duration = std::time::Duration::from_secs(10);

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) enum Kind {
        File,
        Directory,
    }

    thread_local! {
        static FAULT: Cell<Option<Kind>> = const { Cell::new(None) };
        static FAIL_AT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
        static FAIL_WHEN_EXISTS: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
        static SYNCED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
        static PAUSE: RefCell<Option<(Sender<()>, Receiver<()>)>> = const { RefCell::new(None) };
        static PAUSE_LINK: RefCell<Option<(Sender<()>, Receiver<()>)>> = const { RefCell::new(None) };
    }

    /// Before the next file is linked into place in this thread, tell `reached` and wait for
    /// `resume`, so a test can publish the same name from another caller first.
    pub(crate) fn pause_link(reached: Sender<()>, resume: Receiver<()>) {
        PAUSE_LINK.with(|pause| *pause.borrow_mut() = Some((reached, resume)));
    }

    pub(super) fn pause_before_link() {
        PAUSE_LINK.with(|pause| {
            if let Some((reached, resume)) = pause.borrow_mut().take() {
                let _ = reached.send(());
                let _ = resume.recv_timeout(BOUND);
            }
        });
    }

    /// Fail every flush of `kind` in this thread until cleared with `None`.
    pub(crate) fn set(kind: Option<Kind>) {
        FAULT.with(|fault| fault.set(kind));
    }

    /// Fail only the flush of this one directory in this thread, until cleared with `None`.
    pub(crate) fn fail_directory(dir: Option<PathBuf>) {
        FAIL_AT.with(|fail| *fail.borrow_mut() = dir);
    }

    /// Fail directory flushes in this thread once `file` exists, so only the flush that
    /// follows its publication fails. Clear with `None`.
    pub(crate) fn fail_directory_after_publishing(file: Option<PathBuf>) {
        FAIL_WHEN_EXISTS.with(|when| *when.borrow_mut() = file);
    }

    /// Before each directory flush in this thread, tell `reached` and wait for `resume`. The
    /// flush then fails or succeeds as the other faults say, so a test can run another caller
    /// in the gap between publishing a file and the flush of its directory.
    pub(crate) fn pause_directory_flush(reached: Sender<()>, resume: Receiver<()>) {
        PAUSE.with(|pause| *pause.borrow_mut() = Some((reached, resume)));
    }

    /// The directories this thread tried to flush since the last call, in order.
    pub(crate) fn take_synced() -> Vec<PathBuf> {
        SYNCED.with(|synced| std::mem::take(&mut *synced.borrow_mut()))
    }

    pub(super) fn check(kind: Kind) -> std::io::Result<()> {
        if FAULT.with(Cell::get) == Some(kind) {
            return Err(std::io::Error::other("injected flush failure"));
        }
        Ok(())
    }

    pub(super) fn check_directory(dir: &Path) -> std::io::Result<()> {
        SYNCED.with(|synced| synced.borrow_mut().push(dir.to_path_buf()));
        PAUSE.with(|pause| {
            if let Some((reached, resume)) = &*pause.borrow() {
                let _ = reached.send(());
                let _ = resume.recv_timeout(BOUND);
            }
        });
        let published =
            FAIL_WHEN_EXISTS.with(|when| when.borrow().as_deref().is_some_and(Path::exists));
        if published || FAIL_AT.with(|fail| fail.borrow().as_deref() == Some(dir)) {
            return Err(std::io::Error::other("injected flush failure"));
        }
        check(Kind::Directory)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, path::PathBuf};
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
    fn a_failed_file_flush_leaves_nothing_and_a_retry_succeeds() {
        let dir = root();
        let path = dir.path().join("record");
        faults::set(Some(faults::Kind::File));
        let error = create_new(&path, b"data").unwrap_err().to_string();
        assert!(error.contains("Cannot flush"), "{error}");
        assert!(listing(dir.path()).is_empty());
        faults::set(None);
        create_new(&path, b"data").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"data");
    }

    #[test]
    fn a_failed_directory_flush_keeps_the_whole_file_and_a_retry_confirms_it() {
        let dir = root();
        let path = dir.path().join("record");
        faults::set(Some(faults::Kind::Directory));
        let error = create_new(&path, b"data").unwrap_err();
        assert!(error.to_string().contains("Cannot flush"), "{error}");
        assert!(error.hint.as_deref().unwrap().contains("kept"));
        // Published whole, with no temporary name, and never replaced by a second attempt.
        assert_eq!(listing(dir.path()), ["record"]);
        assert_eq!(fs::read(&path).unwrap(), b"data");
        assert!(create_new(&path, b"other").is_err());
        assert!(resync(&path).is_err());
        faults::set(None);
        resync(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"data");
    }

    #[test]
    fn a_caller_that_finds_a_file_before_the_creator_fails_to_flush_keeps_it() {
        use std::sync::mpsc::channel;
        let dir = root();
        let path = dir.path().join("record");
        let (reached, published) = channel();
        let (resume, resumed) = channel();
        let creator = std::thread::scope(|scope| {
            let creator = scope.spawn(|| {
                faults::pause_directory_flush(reached, resumed);
                faults::set(Some(faults::Kind::Directory));
                create_new(&path, b"data")
            });
            // The creator has linked the file and is about to flush its directory.
            published.recv_timeout(faults::BOUND).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"data");
            // Another caller recovers the file, flushes it, and goes on to use it.
            resync(&path).unwrap();
            let _ = resume.send(());
            creator.join().unwrap()
        });
        assert!(creator.is_err());
        assert_eq!(listing(dir.path()), ["record"]);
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

    #[test]
    fn a_write_only_directory_is_not_skipped_and_the_flush_must_succeed() {
        // Mode 0300 can be written and searched but not opened for reading, so its flush
        // fails without the directory being unwritable.
        // SAFETY: `geteuid` takes no arguments, reads no memory and cannot fail.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let dir = root();
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o300)).unwrap();
        let nested = locked.join("child");
        let result = create_private_dir(&nested);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let error = result.unwrap_err();
        assert!(error.to_string().contains("Cannot flush"), "{error}");
        create_private_dir(&nested).unwrap();
    }

    #[test]
    fn a_retry_flushes_every_ancestor_after_a_flush_high_in_the_tree_failed() {
        let dir = root();
        let top = fs::canonicalize(dir.path()).unwrap();
        let nested = top.join("one/two/three");
        // Creation succeeded in full, but the flush of the top directory failed.
        faults::fail_directory(Some(top.clone()));
        assert!(create_private_dir(&nested).is_err());
        assert!(nested.is_dir());
        faults::take_synced();
        // On the retry every directory exists, yet the whole chain is flushed again.
        assert!(create_private_dir(&nested).is_err());
        let attempted = faults::take_synced();
        for expected in [&nested, &top.join("one/two"), &top.join("one"), &top] {
            assert!(
                attempted.contains(expected),
                "{expected:?} in {attempted:?}"
            );
        }
        faults::fail_directory(None);
        create_private_dir(&nested).unwrap();
        let synced = faults::take_synced();
        for expected in [&nested, &top.join("one/two"), &top.join("one"), &top] {
            assert!(synced.contains(expected), "{expected:?} in {synced:?}");
        }
        assert_eq!(synced.last(), Some(&PathBuf::from("/")));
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
