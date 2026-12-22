//! Where hold invoice files may be stored.
//!
//! A hold preimage releases funds, so its file must be readable only by its owner and nobody
//! else may be able to open or replace it. The CLI can guarantee that only where it can set and
//! check Unix owner and mode bits. Elsewhere, such as Windows, where it cannot apply or verify
//! an access control list, every hold file operation refuses with an error instead of
//! falling back to weaker protection.

use crate::{Error, Result};

/// Refuse on a platform where owner-only access cannot be guaranteed for `what`.
pub fn require_private_files(what: &str) -> Result<()> {
    if cfg!(unix) {
        return Ok(());
    }
    Err(Error::usage(format!(
        "{what} is not available on this platform: the CLI cannot guarantee private files here"
    ))
    .with_hint(
        "Hold invoices need files that only their owner can open. Use Linux, macOS, or WSL.",
    ))
}
