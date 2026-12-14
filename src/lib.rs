//! kitfox: drive Firefox-family browsers over WebDriver BiDi with compact text snapshots.
//!
//! The binary is a thin CLI over a per-user daemon that owns the browser session. The library
//! exposes the same pieces so tools can talk to the daemon directly (see `examples/`).

pub mod backend;
pub mod bench;
pub mod bidi;
pub mod browser;
pub mod client;
pub mod control;
pub mod daemon;
pub mod firefox;
pub mod keys;
pub mod mcp;
pub mod overlay;
pub mod paths;
pub mod protocol;
pub mod record;
pub mod snapshot;
pub mod state;
