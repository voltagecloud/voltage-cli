//! Hold invoice preimage files: generation, safe reading, and the hash a receive sends.
//!
//! The caller keeps the file private and unique per invoice. The CLI never accepts a raw
//! preimage in an argument and never prints one: only the SHA-256 hash leaves this module
//! in output, a dry run, or an error.

use crate::{
    Error, Result,
    config::{check_owner, read_private},
    durable::{self, create_new, parent_of},
    output::{Envelope, Outcome},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;
use zeroize::Zeroizing;

const PREIMAGE_BYTES: usize = 32;
const FILE_FORMAT: &str = "Use a file that holds the 32 random bytes as 64 lowercase hex digits. `voltage payments generate-preimage` writes one";

/// Thirty-two secret bytes whose SHA-256 hash is a hold invoice's payment hash.
pub struct Preimage(Zeroizing<[u8; PREIMAGE_BYTES]>);

impl std::fmt::Debug for Preimage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Preimage(<redacted>)")
    }
}

impl Preimage {
    /// Draw 32 bytes from the operating system's CSPRNG.
    pub fn generate() -> Result<Self> {
        let mut bytes = Zeroizing::new([0u8; PREIMAGE_BYTES]);
        getrandom::fill(bytes.as_mut())
            .map_err(|_| Error::usage("The operating system's random source is unavailable"))?;
        Ok(Self(bytes))
    }

    /// Read a private regular file, never following a symlink, and check its format. The
    /// error never repeats the content.
    pub fn read(path: &Path) -> Result<Self> {
        check_directory(path)?;
        std::fs::symlink_metadata(path).map_err(|error| {
            Error::usage(format!(
                "Cannot read preimage file {}: {error}",
                path.display()
            ))
            .with_hint(FILE_FORMAT)
        })?;
        let text = read_private(path)?;
        let digits = text
            .strip_suffix("\r\n")
            .or_else(|| text.strip_suffix('\n'))
            .unwrap_or(&text);
        let mut bytes = Zeroizing::new([0u8; PREIMAGE_BYTES]);
        let valid = digits.len() == PREIMAGE_BYTES * 2
            && digits
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && hex::decode_to_slice(digits, bytes.as_mut()).is_ok();
        if !valid {
            return Err(
                Error::usage(format!("{} is not a 32-byte preimage file", path.display()))
                    .with_hint(FILE_FORMAT),
            );
        }
        Ok(Self(bytes))
    }

    /// The SHA-256 of the 32 bytes as 64 lowercase hex digits: the only form that may be shown
    /// or sent when creating an invoice.
    pub fn payment_hash(&self) -> String {
        hex::encode(Sha256::digest(self.0.as_slice()))
    }

    /// The 64 lowercase hex digits a settlement carries inside its encrypted payload.
    pub fn hex(&self) -> Zeroizing<String> {
        Zeroizing::new(hex::encode(self.0.as_slice()))
    }

    /// Persist a new file before use: exclusive creation with owner-only permissions, never
    /// replacing an existing path. The content and the directory entry are flushed to disk
    /// before the hash may be shown, and a failed flush is an error. A file whose directory flush failed is kept.
    pub fn write_new(&self, path: &Path) -> Result<()> {
        check_directory(path)?;
        // One allocation, so growing the line never leaves an unzeroed copy of the secret.
        let mut line = Zeroizing::new(String::with_capacity(PREIMAGE_BYTES * 2 + 1));
        line.push_str(&self.hex());
        line.push('\n');
        if path.symlink_metadata().is_ok() {
            return Err(refusal(path));
        }
        create_new(path, line.as_bytes()).map_err(|error| {
            if path.symlink_metadata().is_err() {
                return error;
            }
            // The file exists, but that does not make it ours: a competing generator may
            // have published first, and our link then failed. It is ours only if it holds
            // exactly the bytes this call wrote.
            if Self::read(path).is_ok_and(|kept| kept.0 == self.0) {
                // Published but not confirmed on disk, and kept. No hash was shown for it.
                return error.and_hint("Its hash was not shown. Keep the file: `receive --preimage-file` confirms it on disk before use. Or run the command again with a new path.");
            }
            Error::usage(format!(
                "{} already exists; a preimage file is never overwritten",
                path.display()
            ))
            .with_hint("Another process created it first and it was left untouched. It may back an invoice: keep it, and find out what created it before any change. Use a new path for this preimage.")
        })
    }
}

fn refusal(path: &Path) -> Error {
    Error::usage(format!(
        "{} already exists; a preimage file is never overwritten",
        path.display()
    ))
    .with_hint("Pass a path that does not exist yet. Every invoice needs its own preimage.")
}

/// The containing directory must belong to the current user and be closed to everyone else's
/// writes, so nobody can swap the file or its name.
fn check_directory(path: &Path) -> Result<()> {
    durable::require_private_files("A hold preimage file")?;
    if path.file_name().is_none() {
        return Err(Error::usage(format!(
            "{} does not name a file",
            path.display()
        )));
    }
    let dir = parent_of(path);
    let meta = std::fs::metadata(dir).map_err(|error| {
        Error::usage(format!("Cannot use directory {}: {error}", dir.display()))
    })?;
    if !meta.is_dir() {
        return Err(Error::usage(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    check_owner(&meta)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o022 != 0 {
            return Err(Error::usage(format!(
                "{} must not be writable by group or others",
                dir.display()
            ))
            .with_hint(
                "Keep preimage files in a private directory, such as one created with mode 700.",
            ));
        }
    }
    Ok(())
}

/// What `generate-preimage` reports: the hash, never the bytes.
#[derive(Serialize)]
pub struct Generated<'a> {
    payment_hash: String,
    preimage_file: &'a Path,
}

/// What a preview shows: the file it would create, and nothing secret because nothing exists.
#[derive(Serialize)]
struct Described<'a> {
    operation: &'static str,
    would_create: &'a Path,
    mode: &'static str,
    notes: [&'static str; 2],
}

/// Refuse a path that creation would refuse, so a preview does not promise a failure.
pub fn check_new(path: &Path) -> Result<()> {
    check_directory(path)?;
    if path.symlink_metadata().is_ok() {
        return Err(refusal(path));
    }
    Ok(())
}

pub fn described(path: &Path) -> Result<Envelope> {
    Ok(Envelope::new(
        None,
        serde_json::to_value(Described {
            operation: "payments generate-preimage",
            would_create: path,
            mode: "0600",
            notes: [
                "Nothing was drawn or written. A real run draws 32 random bytes from the operating system and shows only their SHA-256 hash.",
                "Keep one file per invoice and never share it before you settle.",
            ],
        })?,
        None,
        Outcome::DryRun,
    ))
}

impl Preimage {
    /// The result of creating the file at `path`.
    pub fn generated<'a>(&self, path: &'a Path) -> Generated<'a> {
        Generated {
            payment_hash: self.payment_hash(),
            preimage_file: path,
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::config::new_private;
    use std::fs;
    use std::io::Write;

    fn private_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    const KNOWN: &str = "0101010101010101010101010101010101010101010101010101010101010101";
    // SHA-256 of 32 bytes of 0x01.
    const KNOWN_HASH: &str = "72cd6e8422c407fb6d098690f1130b7ded7ec2f7f5e1d30bd9d521f015363793";

    #[test]
    fn a_generated_file_round_trips_and_reports_only_its_hash() {
        let dir = private_dir();
        let path = dir.path().join("preimage");
        let preimage = Preimage::generate().unwrap();
        preimage.write_new(&path).unwrap();
        let again = Preimage::read(&path).unwrap();
        assert_eq!(again.payment_hash(), preimage.payment_hash());
        assert_eq!(again.payment_hash().len(), 64);
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.len(), 65);
        assert_eq!(text.trim_end(), preimage.hex().as_str());
        assert_ne!(Preimage::generate().unwrap().hex(), preimage.hex());
    }

    #[test]
    fn the_hash_is_the_sha256_of_the_raw_bytes() {
        let dir = private_dir();
        let path = dir.path().join("preimage");
        let mut file = new_private(&path).unwrap();
        writeln!(file, "{KNOWN}").unwrap();
        assert_eq!(Preimage::read(&path).unwrap().payment_hash(), KNOWN_HASH);
    }

    #[test]
    fn a_new_file_is_owner_only_and_never_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_dir();
        let path = dir.path().join("preimage");
        Preimage::generate().unwrap().write_new(&path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let before = fs::read(&path).unwrap();
        let error = Preimage::generate().unwrap().write_new(&path).unwrap_err();
        assert!(error.to_string().contains("never overwritten"));
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn a_symlink_is_never_followed_or_written_through() {
        let dir = private_dir();
        let target = dir.path().join("target");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(Preimage::generate().unwrap().write_new(&link).is_err());
        assert!(!target.exists());
        fs::write(&target, format!("{KNOWN}\n")).unwrap();
        assert!(Preimage::read(&link).is_err());
    }

    #[test]
    fn unsafe_permissions_and_directories_are_rejected() {
        use std::os::unix::fs::PermissionsExt;
        let dir = private_dir();
        let path = dir.path().join("preimage");
        fs::write(&path, format!("{KNOWN}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Preimage::read(&path).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(Preimage::read(&path).is_ok());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o770)).unwrap();
        assert!(Preimage::read(&path).is_err());
        let fresh = dir.path().join("fresh");
        assert!(Preimage::generate().unwrap().write_new(&fresh).is_err());
        assert!(!fresh.exists());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(check_new(&dir.path().join("new")).is_ok());
        assert!(check_new(&path).is_err());
    }

    #[test]
    fn a_missing_directory_or_file_name_is_rejected() {
        let dir = private_dir();
        let missing = dir.path().join("absent").join("preimage");
        assert!(Preimage::generate().unwrap().write_new(&missing).is_err());
        assert!(
            Preimage::generate()
                .unwrap()
                .write_new(Path::new("/"))
                .is_err()
        );
        assert!(Preimage::read(&dir.path().join("absent")).is_err());
        let file_parent = dir.path().join("plain");
        fs::write(&file_parent, "x").unwrap();
        assert!(
            Preimage::generate()
                .unwrap()
                .write_new(&file_parent.join("preimage"))
                .is_err()
        );
    }

    #[test]
    fn malformed_files_are_rejected_without_echoing_their_content() {
        let dir = private_dir();
        for (index, content) in [
            "",
            "abc",
            &"AB".repeat(32),
            &format!("{KNOWN}00"),
            &KNOWN.replace('0', "g"),
            "secret-material-must-not-leak-into-an-error-message-0123456789abcdef0123",
        ]
        .into_iter()
        .enumerate()
        {
            let path = dir.path().join(format!("file{index}"));
            let mut file = new_private(&path).unwrap();
            file.write_all(content.as_bytes()).unwrap();
            let error = Preimage::read(&path).unwrap_err().to_string();
            assert!(error.contains("is not a 32-byte preimage file"));
            assert!(!error.contains(content) || content.is_empty());
        }
    }

    #[test]
    fn a_trailing_newline_is_optional() {
        let dir = private_dir();
        for (name, content) in [
            ("lf", format!("{KNOWN}\n")),
            ("crlf", format!("{KNOWN}\r\n")),
            ("bare", KNOWN.into()),
        ] {
            let path = dir.path().join(name);
            let mut file = new_private(&path).unwrap();
            file.write_all(content.as_bytes()).unwrap();
            assert_eq!(Preimage::read(&path).unwrap().payment_hash(), KNOWN_HASH);
        }
    }

    #[test]
    fn a_failed_file_flush_leaves_no_file_and_a_retry_works() {
        use crate::durable::faults::{self, Kind};
        let dir = private_dir();
        let path = dir.path().join("preimage");
        let preimage = Preimage::generate().unwrap();
        faults::set(Some(Kind::File));
        let error = preimage.write_new(&path).unwrap_err().to_string();
        assert!(error.contains("Cannot flush"), "{error}");
        assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
        faults::set(None);
        preimage.write_new(&path).unwrap();
        assert_eq!(
            Preimage::read(&path).unwrap().payment_hash(),
            preimage.payment_hash()
        );
    }

    /// Two generators race for one path. The loser's link fails after the winner published, so
    /// it must refuse without deletion advice, leave the winner's bytes, and show no secret.
    #[test]
    fn a_generator_that_loses_the_race_refuses_without_advising_deletion() {
        use crate::durable::faults;
        use std::sync::mpsc::channel;
        let dir = private_dir();
        let path = dir.path().join("preimage");
        let (winner, loser) = (Preimage::generate().unwrap(), Preimage::generate().unwrap());
        let (reached, at_link) = channel();
        let (resume, resumed) = channel();
        let error = std::thread::scope(|scope| {
            let run = scope.spawn(|| {
                faults::pause_link(reached, resumed);
                loser.write_new(&path)
            });
            at_link.recv_timeout(faults::BOUND).unwrap();
            winner.write_new(&path).unwrap();
            let _ = resume.send(());
            run.join().unwrap().unwrap_err()
        });
        let shown = format!("{error} {}", error.hint.as_deref().unwrap_or_default());
        assert!(
            shown.contains("already exists") && shown.contains("untouched"),
            "{shown}"
        );
        assert!(!shown.to_lowercase().contains("delete"), "{shown}");
        for secret in [winner.hex(), loser.hex()] {
            assert!(!shown.contains(secret.as_str()), "{shown}");
        }
        assert_eq!(Preimage::read(&path).unwrap().hex(), winner.hex());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_failed_directory_flush_keeps_the_file_and_it_can_be_confirmed_or_replaced_at_a_new_path() {
        use crate::durable::{
            faults::{self, Kind},
            resync,
        };
        let dir = private_dir();
        let path = dir.path().join("preimage");
        let preimage = Preimage::generate().unwrap();
        faults::set(Some(Kind::Directory));
        let error = preimage.write_new(&path).unwrap_err();
        assert!(error.to_string().contains("Cannot flush"), "{error}");
        assert!(
            error
                .hint
                .as_deref()
                .unwrap()
                .contains("hash was not shown")
        );
        // Kept whole, so another caller that found it is not left with nothing.
        assert_eq!(Preimage::read(&path).unwrap().hex(), preimage.hex());
        // A second attempt at the same path never replaces it.
        let again = Preimage::generate().unwrap();
        let error = again.write_new(&path).unwrap_err().to_string();
        assert!(error.contains("already exists"), "{error}");
        assert_eq!(Preimage::read(&path).unwrap().hex(), preimage.hex());
        assert!(resync(&path).is_err());
        faults::set(None);
        resync(&path).unwrap();
        let fresh = dir.path().join("second");
        again.write_new(&fresh).unwrap();
        assert_eq!(
            Preimage::read(&fresh).unwrap().payment_hash(),
            again.payment_hash()
        );
    }

    #[test]
    fn a_file_survives_a_restart_whole_and_without_temporary_names() {
        let dir = private_dir();
        let path = dir.path().join("preimage");
        let preimage = Preimage::generate().unwrap();
        preimage.write_new(&path).unwrap();
        // A new process sees only what is on disk.
        let names: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(names.len(), 1);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{}\n", preimage.hex().as_str())
        );
    }
}

/// Where private files cannot be guaranteed, a preimage file is neither written nor read.
#[cfg(all(test, not(unix)))]
mod unsupported_platform {
    use super::*;

    #[test]
    fn a_preimage_is_refused_in_both_directions_without_touching_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preimage");
        let error = Preimage::generate().unwrap().write_new(&path).unwrap_err();
        assert!(error.to_string().contains("not available on this platform"));
        assert!(!path.exists());
        std::fs::write(&path, format!("{}\n", "01".repeat(32))).unwrap();
        let error = Preimage::read(&path).unwrap_err();
        assert!(error.to_string().contains("not available on this platform"));
        assert!(check_new(&dir.path().join("other")).is_err());
    }
}
