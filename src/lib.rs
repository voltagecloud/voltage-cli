//! Command-line access to the Voltage API.
//!
//! `config`, `registry`, and `secret` are public so integration tests can seed saved
//! credentials and walk the operation contract; everything else is process-internal.

mod all_orgs;
mod api;
mod auth;
mod backoff;
mod balance;
mod cli;
pub mod config;
mod context;
mod dry_run;
mod durable;
mod error;
mod feedback;
mod greeting;
mod input;
mod output;
mod payment;
mod pick;
mod preimage;
mod price;
mod progress;
mod qr;
pub mod registry;
pub mod secret;
mod startup;
mod style;
mod terminal;
mod timeline;
mod wallet_currency;
mod wallet_shortlist;
mod watch;
mod wordmark;

// The hold settlement envelope, added in the next change, is built with this crate.
use jose_rs as _;

pub(crate) use error::{Error, Result};
pub use startup::run;
